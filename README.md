# NeoC AWS JSON client

`aws.luau` signs root-path JSON POSTs with AWS Signature Version 4 and sends them
with NeoC's asynchronous `lib:http` client. It includes a DynamoDB GetItem helper.
Package the file with your Luau app and grant `lib:http`, `lib:chrono`, `lib:hash`,
`lib:hmac` and `lib:hex` in the app manifest.

```luau
local aws = require("aws")
local reply, status, message = aws.dynamodb_get_item({
    endpoint = "http://localstack:4566",
    region = "us-east-1",
    access_key = "test",
    secret_key = "test",
}, '{"TableName":"bench","Key":{"id":{"S":"one"}}}')
assert(reply, tostring(status) .. " " .. tostring(message))
print(reply:get("Item"):get("id"):get("S"))
```

Use injected credentials for AWS. The config accepts a `session_token`, `timeout`
in seconds, and a `content_type` override for another AWS JSON API version. The
caller supplies the serialized request body. Pass an explicit endpoint and region.
The helper returns the JSON handle and HTTP status, or nil, status and response
text for an HTTP error. Transport errors propagate from `lib:http`.

Run `neoc run aws.test.lua --no-prompt` from the checkout. The signature fixtures were generated independently
with Botocore. NeoCloud's OpenResty benchmark exercises GetItem against LocalStack.
