-- SigV4 client for AWS JSON APIs with root-path POST requests.
local http = require("lib:http")
local chrono = require("lib:chrono")
local hash = require("lib:hash")
local hmac = require("lib:hmac")
local hex = require("lib:hex")

local aws = {}

local function sha256(data)
    return hex.encode(hash.hash("sha256", data))
end

local function sign(key, data)
    return hmac.hmac("sha256", key, data)
end

function aws.sign_json(config, service, target, body, timestamp)
    local _, host = string.match(config.endpoint, "^(https?)://([%w%.%-:]+)/*$")
    assert(host, "expected an HTTP(S) endpoint without a path")
    local date = string.sub(timestamp, 1, 8)
    local scope = date .. "/" .. config.region .. "/" .. service .. "/aws4_request"
    local content_type = config.content_type or "application/x-amz-json-1.0"
    local canonical_headers = "content-type:" .. content_type .. "\nhost:" .. host
        .. "\nx-amz-date:" .. timestamp
    local signed_headers = "content-type;host;x-amz-date"
    if config.session_token then
        canonical_headers ..= "\nx-amz-security-token:" .. config.session_token
        signed_headers ..= ";x-amz-security-token"
    end
    canonical_headers ..= "\nx-amz-target:" .. target .. "\n"
    signed_headers ..= ";x-amz-target"

    local canonical = table.concat({ "POST", "/", "", canonical_headers, signed_headers, sha256(body) }, "\n")
    local message = table.concat({ "AWS4-HMAC-SHA256", timestamp, scope, sha256(canonical) }, "\n")
    local key = sign(sign(sign(sign("AWS4" .. config.secret_key, date), config.region), service), "aws4_request")
    return {
        ["content-type"] = content_type,
        ["x-amz-date"] = timestamp,
        ["x-amz-security-token"] = config.session_token,
        ["x-amz-target"] = target,
        authorization = "AWS4-HMAC-SHA256 Credential=" .. config.access_key .. "/" .. scope
            .. ", SignedHeaders=" .. signed_headers .. ", Signature=" .. hex.encode(sign(key, message)),
    }
end

function aws.request_json(config, service, target, body)
    local timestamp = chrono.utc_now():format("%Y%m%dT%H%M%SZ")
    local response = http.fetch(string.gsub(config.endpoint, "/+$", "") .. "/", {
        method = "POST",
        body = body,
        timeout = config.timeout or 5,
        follow_redirects = false,
        headers = aws.sign_json(config, service, target, body, timestamp),
    })
    if not response:ok() then
        return nil, response:status(), response:text()
    end
    return response:json(), response:status()
end

function aws.dynamodb_get_item(config, body)
    return aws.request_json(config, "dynamodb", "DynamoDB_20120810.GetItem", body)
end

return aws
