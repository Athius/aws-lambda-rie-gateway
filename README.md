# aws-lambda-rie-gateway

Convert a normal HTTP request into an API Gateway HTTP API payload for [aws-lambda-rie](https://github.com/aws/aws-lambda-runtime-interface-emulator).

## Usage

1. Start a Lambda container with `aws-lambda-rie`, for example:
   `docker run -p 9000:8080 0123456789012.dkr.ecr.ap-northeast-1.amazonaws.com/your-awesome-app:<image-tag>`
2. Start this gateway:
   `cargo run`
3. Send a normal HTTP request to the gateway:
   `curl http://localhost:8080/hello`

See the AWS and `aws-lambda-rie` docs for Lambda container setup details:

- https://docs.aws.amazon.com/lambda/latest/dg/images-test.html
- https://github.com/aws/aws-lambda-runtime-interface-emulator

## Options

The gateway supports these runtime settings:

- `BIND` or `--bind`: listen address. Default: `127.0.0.1:8080`
- `TARGET_URL` or `--target-url`: upstream RIE URL. Default: `http://localhost:9000`
- `RESPONSE_TYPE` or `--response-type`: upstream Lambda response format. Default: `auto`

`RESPONSE_TYPE` accepts:

- `auto`: detect the response format automatically. This is the default.
- `proxy`: force `ApiGatewayProxyResponse` decoding.
- `v2`: force `ApiGatewayV2httpResponse` decoding.

Examples:

- `cargo run -- --response-type proxy`
- `RESPONSE_TYPE=v2 cargo run`

## Docker

### From the public image

Run:

`docker run --rm --env TARGET_URL=http://rie_app:8080 --publish 8080:8080 public.ecr.aws/eagletmt/aws-lambda-rie-gateway`

If your Lambda returns API Gateway v1 responses, set:

`docker run --rm --env TARGET_URL=http://rie_app:8080 --env RESPONSE_TYPE=proxy --publish 8080:8080 public.ecr.aws/eagletmt/aws-lambda-rie-gateway`

### From source

1. Build the image:
   `docker build --tag aws-lambda-rie-gateway .`
2. Run it:
   `docker run --rm --env TARGET_URL=http://rie_app:8080 --publish 8080:8080 aws-lambda-rie-gateway`
