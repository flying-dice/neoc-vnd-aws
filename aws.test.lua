local t = require("lib:test")
local aws = require("aws")
local body = '{"TableName":"bench","Key":{"id":{"S":"one"}}}'
local config = {
    endpoint = "http://localstack:4566",
    region = "us-east-1",
    access_key = "test",
    secret_key = "test",
}
local timestamp = "20261204T010203Z"
local target = "DynamoDB_20120810.GetItem"

t.describe("AWS JSON SigV4", function()
    t.test("signs a DynamoDB request with a port in the host", function()
        local headers = aws.sign_json(config, "dynamodb", target, body, timestamp)
        t.expect(headers.authorization):toBe("AWS4-HMAC-SHA256 Credential=test/20261204/us-east-1/dynamodb/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-target, Signature=953dfb215d9cebe12e3ac1813de2ed7e8a6eda4073abccd2dfa3dd6ce1d6765b")
    end)
    t.test("signs temporary credentials with the security token", function()
        local session = table.clone(config)
        session.session_token = "opaque-session"
        local headers = aws.sign_json(session, "dynamodb", target, body, timestamp)
        t.expect(headers.authorization):toBe("AWS4-HMAC-SHA256 Credential=test/20261204/us-east-1/dynamodb/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token;x-amz-target, Signature=d6ac1a886305c98939928e9e5f885813653117260fc0a5583a650f5f4e1779c9")
    end)
end)
