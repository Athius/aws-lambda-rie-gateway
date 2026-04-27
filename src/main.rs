use std::{
    convert::TryFrom,
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};

use aws_lambda_events::{
    apigw::{ApiGatewayProxyResponse, ApiGatewayV2httpResponse},
    encodings::Body as LambdaBody,
};
use base64::Engine as _;
use bytes::Buf as _;
use chrono::Utc;
use clap::Parser as _;
use hyper::{
    body::{Body as _, Incoming},
    service::service_fn,
};
use serde::Serialize;
use tokio::net::TcpListener;

#[derive(Debug, clap::Parser)]
struct Opt {
    /// Bind address
    #[clap(short, long, env, default_value = "127.0.0.1:8080")]
    bind: String,
    /// Target root URL of RIE
    #[clap(short, long, env, default_value = "http://localhost:9000")]
    target_url: String,
    /// Lambda response payload type returned by the upstream function
    #[clap(long, env, value_enum, default_value_t = ResponseType::Auto)]
    response_type: ResponseType,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum ResponseType {
    #[value(name = "auto")]
    Auto,
    #[value(name = "proxy", alias = "v1")]
    Proxy,
    #[value(name = "v2", alias = "http-api-v2")]
    V2,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiGatewayV2RequestPayload {
    version: String,
    route_key: String,
    raw_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_query_string: Option<String>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    headers: HashMap<String, String>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    query_string_parameters: HashMap<String, String>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    path_parameters: HashMap<String, String>,
    request_context: ApiGatewayV2RequestContextPayload,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    stage_variables: HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    is_base64_encoded: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiGatewayV2RequestContextPayload {
    route_key: String,
    account_id: String,
    stage: String,
    request_id: String,
    #[serde(rename = "apiId")]
    api_id: String,
    domain_name: String,
    domain_prefix: String,
    time: String,
    time_epoch: i64,
    http: ApiGatewayV2RequestContextHttpPayload,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiGatewayV2RequestContextHttpPayload {
    method: String,
    path: String,
    protocol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_agent: Option<String>,
}

struct TokioIo<T> {
    inner: T,
}

struct NormalizedLambdaResponse {
    status_code: i64,
    headers: hyper::HeaderMap,
    multi_value_headers: hyper::HeaderMap,
    body: Option<LambdaBody>,
    is_base64_encoded: bool,
    cookies: Vec<String>,
}

impl<T> TokioIo<T> {
    fn new(inner: T) -> Self {
        Self { inner }
    }
}

impl<T> hyper::rt::Read for TokioIo<T>
where
    T: tokio::io::AsyncRead + Unpin,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<Result<(), std::io::Error>> {
        let filled = {
            let mut read_buf = unsafe { tokio::io::ReadBuf::uninit(buf.as_mut()) };

            match tokio::io::AsyncRead::poll_read(Pin::new(&mut self.inner), cx, &mut read_buf) {
                Poll::Ready(Ok(())) => read_buf.filled().len(),
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => return Poll::Pending,
            }
        };

        unsafe {
            buf.advance(filled);
        }

        Poll::Ready(Ok(()))
    }
}

impl<T> hyper::rt::Write for TokioIo<T>
where
    T: tokio::io::AsyncWrite + Unpin,
{
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, std::io::Error>> {
        tokio::io::AsyncWrite::poll_write(Pin::new(&mut self.inner), cx, buf)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), std::io::Error>> {
        tokio::io::AsyncWrite::poll_flush(Pin::new(&mut self.inner), cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), std::io::Error>> {
        tokio::io::AsyncWrite::poll_shutdown(Pin::new(&mut self.inner), cx)
    }

    fn is_write_vectored(&self) -> bool {
        tokio::io::AsyncWrite::is_write_vectored(&self.inner)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<Result<usize, std::io::Error>> {
        tokio::io::AsyncWrite::poll_write_vectored(Pin::new(&mut self.inner), cx, bufs)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::builder()
                .with_default_directive(tracing_subscriber::filter::LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();
    let Opt {
        bind,
        target_url,
        response_type,
    } = Opt::parse();

    let listener = if let Some(listener) = listenfd::ListenFd::from_env().take_tcp_listener(0)? {
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        tracing::info!("Listen {}", addr);
        TcpListener::from_std(listener)?
    } else {
        let listener = TcpListener::bind(&bind).await?;
        tracing::info!("Listen {}", listener.local_addr()?);
        listener
    };

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("Shutting down...");
                break;
            }
            accept_result = listener.accept() => {
                let (stream, remote_addr) = accept_result?;
                let target_url = target_url.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request| {
                        handle(
                            target_url.clone(),
                            response_type,
                            Some(remote_addr.ip().to_string()),
                            request,
                        )
                    });

                    if let Err(error) = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await
                    {
                        tracing::error!("Failed to serve connection: {error}");
                    }
                });
            }
        }
    }

    Ok(())
}

async fn handle(
    target_url: String,
    response_type: ResponseType,
    source_ip: Option<String>,
    request: hyper::Request<Incoming>,
) -> Result<hyper::Response<LambdaBody>, anyhow::Error> {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let protocol = request.version();
    let headers = request.headers().clone();
    let query_string_parameters = uri
        .query()
        .map(|query| {
            url::form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();

    let body = collect_body(request.into_body()).await?;

    let datetime = Utc::now();
    let user_agent = headers
        .get(hyper::header::USER_AGENT)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());

    let payload = ApiGatewayV2RequestPayload {
        version: "2.0".to_owned(),
        route_key: "$default".to_owned(),
        raw_path: uri.path().to_owned(),
        raw_query_string: uri.query().map(str::to_owned),
        headers: flatten_headers(&headers),
        query_string_parameters,
        path_parameters: HashMap::new(),
        request_context: ApiGatewayV2RequestContextPayload {
            route_key: "$default".to_owned(),
            account_id: String::new(),
            stage: "$default".to_owned(),
            request_id: String::new(),
            api_id: String::new(),
            domain_name: String::new(),
            domain_prefix: String::new(),
            time: datetime.format("%d/%b/%Y:%T %z").to_string(),
            time_epoch: datetime.timestamp_millis(),
            http: ApiGatewayV2RequestContextHttpPayload {
                method: method.as_str().to_owned(),
                path: uri.path().to_owned(),
                protocol: format!("{protocol:?}"),
                source_ip,
                user_agent,
            },
        },
        stage_variables: HashMap::new(),
        body: if body.is_empty() {
            None
        } else {
            Some(base64::engine::general_purpose::STANDARD.encode(&body))
        },
        is_base64_encoded: true,
    };

    tracing::info!(
        "Send upstream request: {}",
        serde_json::to_string(&payload)?
    );

    let resp = reqwest::Client::new()
        .post(format!(
            "{}/2015-03-31/functions/function/invocations",
            target_url
        ))
        .json(&payload)
        .send()
        .await?;

    let lambda_response = decode_lambda_response(response_type, resp).await?;

    let status = hyper::StatusCode::from_u16(u16::try_from(lambda_response.status_code)?)?;
    let mut builder = hyper::Response::builder().status(status);
    let response_headers = builder.headers_mut().unwrap();
    extend_headers(response_headers, &lambda_response.headers);
    extend_headers(response_headers, &lambda_response.multi_value_headers);
    append_cookies(response_headers, &lambda_response.cookies)?;

    let body = match lambda_response.body {
        Some(body) if lambda_response.is_base64_encoded => {
            match base64::engine::general_purpose::STANDARD.decode(body.as_ref()) {
                Ok(decoded_bytes) => LambdaBody::from(decoded_bytes),
                Err(error) => {
                    tracing::warn!(
                        "Lambda response signaled it was base64, but could not decode it: {}",
                        error
                    );
                    body
                }
            }
        }
        Some(body) => body,
        None => LambdaBody::Empty,
    };

    Ok(builder.body(body)?)
}

async fn decode_lambda_response(
    response_type: ResponseType,
    response: reqwest::Response,
) -> Result<NormalizedLambdaResponse, anyhow::Error> {
    let payload = response.bytes().await?;
    let payload: serde_json::Value = serde_json::from_slice(&payload).map_err(|error| {
        tracing::error!("Failed to parse upstream response as JSON: {error:?}");
        error
    })?;

    let response_type = match response_type {
        ResponseType::Auto => detect_response_type(&payload),
        response_type => response_type,
    };
    tracing::info!("Decoding upstream response as {:?}", response_type);

    match response_type {
        ResponseType::Proxy => {
            let response: ApiGatewayProxyResponse =
                serde_json::from_value(payload).map_err(|error| {
                    tracing::error!("Failed to decode upstream proxy response: {error:?}");
                    error
                })?;
            tracing::info!("Received upstream proxy response: {:?}", response);

            Ok(NormalizedLambdaResponse {
                status_code: response.status_code,
                headers: response.headers,
                multi_value_headers: response.multi_value_headers,
                body: response.body,
                is_base64_encoded: response.is_base64_encoded,
                cookies: Vec::new(),
            })
        }
        ResponseType::V2 => {
            let response: ApiGatewayV2httpResponse =
                serde_json::from_value(payload).map_err(|error| {
                    tracing::error!("Failed to decode upstream v2 response: {error:?}");
                    error
                })?;
            tracing::info!("Received upstream v2 response: {:?}", response);

            Ok(NormalizedLambdaResponse {
                status_code: response.status_code,
                headers: response.headers,
                multi_value_headers: response.multi_value_headers,
                body: response.body,
                is_base64_encoded: response.is_base64_encoded,
                cookies: response.cookies,
            })
        }
        ResponseType::Auto => unreachable!("auto mode is resolved before decoding"),
    }
}

async fn collect_body(mut body: Incoming) -> Result<Vec<u8>, anyhow::Error> {
    let mut collected = Vec::new();

    while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        let frame = frame?;
        if let Ok(mut data) = frame.into_data() {
            let chunk = data.copy_to_bytes(data.remaining());
            collected.extend_from_slice(chunk.as_ref());
        }
    }

    Ok(collected)
}

fn flatten_headers(headers: &hyper::HeaderMap) -> HashMap<String, String> {
    let mut flattened = HashMap::new();

    for (name, value) in headers {
        let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
        flattened
            .entry(name.as_str().to_owned())
            .and_modify(|existing: &mut String| {
                existing.push(',');
                existing.push_str(&value);
            })
            .or_insert(value);
    }

    flattened
}

fn detect_response_type(payload: &serde_json::Value) -> ResponseType {
    if payload
        .as_object()
        .is_some_and(|object| object.contains_key("cookies"))
    {
        ResponseType::V2
    } else {
        ResponseType::Proxy
    }
}

fn extend_headers(target: &mut hyper::HeaderMap, source: &hyper::HeaderMap) {
    for (name, value) in source {
        target.append(name, value.clone());
    }
}

fn append_cookies(headers: &mut hyper::HeaderMap, cookies: &[String]) -> Result<(), anyhow::Error> {
    for cookie in cookies {
        headers.append(hyper::header::SET_COOKIE, cookie.parse()?);
    }

    Ok(())
}

type HashMap<K, V> = std::collections::HashMap<K, V>;

#[cfg(test)]
mod tests {
    use super::{detect_response_type, ResponseType};

    #[test]
    fn auto_detects_v2_responses_from_cookies_field() {
        let payload = serde_json::json!({
            "statusCode": 200,
            "headers": {},
            "body": "ok",
            "cookies": [],
        });

        assert!(matches!(detect_response_type(&payload), ResponseType::V2));
    }

    #[test]
    fn auto_detects_proxy_responses_without_cookies_field() {
        let payload = serde_json::json!({
            "statusCode": 200,
            "headers": {},
            "body": "ok",
        });

        assert!(matches!(
            detect_response_type(&payload),
            ResponseType::Proxy
        ));
    }
}
