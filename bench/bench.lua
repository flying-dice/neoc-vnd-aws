-- aws's operations for the kit's bench: this module under neoc, the same SigV4 client written for Lute (bench.lute.luau)
-- under Lute. Signing runs at a fixed time and both sides answer with the authorization header, which the check
-- compares: the two must sign identically. Requests go to the loopback server of server.py, which verifies every
-- signature, and each side answers with the same text for what it read.
local harness = require("harness")
local workloads = require("workloads")
local process = require("@lute/process")
local aws = require("aws")

local base = workloads.start(process)
local config = workloads.config(base)
local sizes = workloads.sizes

local signing = workloads.sign_config()

local function sign(body)
    return function()
        return aws.sign_json(signing, "dynamodb", "DynamoDB_20120810.PutItem", body, workloads.timestamp).authorization
    end
end

local function get_item()
    local reply, status = aws.dynamodb_get_item(config, workloads.get_item_body)
    assert(reply, "get_item answered " .. tostring(status))
    return reply
end

local function scan()
    local reply, status = aws.request_json(config, "dynamodb", "DynamoDB_20120810.Scan", "{}")
    assert(reply, "scan answered " .. tostring(status))
    return reply
end

harness.run({
    { name = "sign_small", fn = sign(workloads.blob_body(sizes.small)) },
    { name = "sign_large", fn = sign(workloads.blob_body(sizes.large)) },
    {
        name = "get_item",
        fn = get_item,
        check = function(reply)
            return workloads.verdict("get_item", reply)
        end,
    },
    {
        name = "scan",
        fn = scan,
        check = function(reply)
            return workloads.verdict("scan", reply)
        end,
    },
})
