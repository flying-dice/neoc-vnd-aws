local aws = require("aws")
local reply, status, message = aws.dynamodb_get_item({
    endpoint = "http://localstack:4566",
    region = "us-east-1",
    access_key = "test",
    secret_key = "test",
}, '{"TableName":"bench","Key":{"id":{"S":"one"}}}')
assert(reply, tostring(status) .. " " .. tostring(message))
print(reply:get("Item"):get("id"):get("S"))
