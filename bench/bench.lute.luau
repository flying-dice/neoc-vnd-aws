-- aws's Lute reference: the same SigV4 client written for Lute, the way a Lute script would write it. It is the
-- algorithm of the previous Luau client (compat/aws.luau, which needs neoc's `lib:` modules and cannot run on Lute) over
-- Lute's own library: `@lute/crypto`'s SHA-256, an HMAC built from it (RFC 2104), `@lute/net`'s HTTP client (libcurl)
-- and `@std/json`. It signs at the same fixed time, and the harness compares every result with the module's, so a
-- side that signs differently cannot pass. Lute hands a script its arguments through @lute/process, so the script
-- passes them to the harness (the kit's runtime=lute among them).
local harness = require("./harness")
local workloads = require("./workloads")
local crypto = require("@lute/crypto")
local json = require("@std/json")
local net = require("@lute/net")
local process = require("@lute/process")

local function hex(bytes: buffer): string
	local out = table.create(buffer.len(bytes))
	for i = 0, buffer.len(bytes) - 1 do
		out[i + 1] = string.format("%02x", buffer.readu8(bytes, i))
	end
	return table.concat(out)
end

local function sha256(data: string): buffer
	return crypto.digest(crypto.hash.sha256, data)
end

-- RFC 2104 over SHA-256 (64-byte blocks).
local function hmac(key: buffer, data: string): buffer
	if buffer.len(key) > 64 then
		key = sha256(buffer.tostring(key))
	end
	local ipad, opad = buffer.create(64), buffer.create(64)
	for i = 0, 63 do
		local byte = if i < buffer.len(key) then buffer.readu8(key, i) else 0
		buffer.writeu8(ipad, i, bit32.bxor(byte, 0x36))
		buffer.writeu8(opad, i, bit32.bxor(byte, 0x5c))
	end
	local inner = sha256(buffer.tostring(ipad) .. data)
	return sha256(buffer.tostring(opad) .. buffer.tostring(inner))
end

local function sign_json(config, service: string, target: string, body: string, timestamp: string)
	local _, host = string.match(config.endpoint, "^(https?)://([%w%.%-:]+)/*$")
	assert(host, "expected an HTTP(S) endpoint without a path")
	local date = string.sub(timestamp, 1, 8)
	local scope = date .. "/" .. config.region .. "/" .. service .. "/aws4_request"
	local content_type = config.content_type or "application/x-amz-json-1.0"
	local canonical_headers = "content-type:" .. content_type .. "\nhost:" .. host .. "\nx-amz-date:" .. timestamp
	local signed_headers = "content-type;host;x-amz-date"
	if config.session_token then
		canonical_headers ..= "\nx-amz-security-token:" .. config.session_token
		signed_headers ..= ";x-amz-security-token"
	end
	canonical_headers ..= "\nx-amz-target:" .. target .. "\n"
	signed_headers ..= ";x-amz-target"
	local canonical = table.concat({ "POST", "/", "", canonical_headers, signed_headers, hex(sha256(body)) }, "\n")
	local message = table.concat({ "AWS4-HMAC-SHA256", timestamp, scope, hex(sha256(canonical)) }, "\n")
	local key = hmac(buffer.fromstring("AWS4" .. config.secret_key), date)
	key = hmac(key, config.region)
	key = hmac(key, service)
	key = hmac(key, "aws4_request")
	return {
		["content-type"] = content_type,
		["x-amz-date"] = timestamp,
		["x-amz-security-token"] = config.session_token,
		["x-amz-target"] = target,
		authorization = "AWS4-HMAC-SHA256 Credential=" .. config.access_key .. "/" .. scope .. ", SignedHeaders="
			.. signed_headers .. ", Signature=" .. hex(hmac(key, message)),
	}
end

local function request_json(config, service: string, target: string, body: string)
	local timestamp = os.date("!%Y%m%dT%H%M%SZ")
	local response = net.client.request(string.gsub(config.endpoint, "/+$", "") .. "/", {
		method = "POST",
		body = body,
		headers = sign_json(config, service, target, body, timestamp),
	})
	assert(response.ok, "answered " .. tostring(response.status))
	return json.deserialize(response.body)
end

local base = workloads.start(process)
local config = workloads.config(base)
local sizes = workloads.sizes

local signing = workloads.sign_config()

local function sign(body: string)
	return function()
		return sign_json(signing, "dynamodb", "DynamoDB_20120810.PutItem", body, workloads.timestamp).authorization
	end
end

harness.run({
	{ name = "sign_small", fn = sign(workloads.blob_body(sizes.small)) },
	{ name = "sign_large", fn = sign(workloads.blob_body(sizes.large)) },
	{
		name = "get_item",
		fn = function()
			return request_json(config, "dynamodb", "DynamoDB_20120810.GetItem", workloads.get_item_body)
		end,
		check = function(reply)
			return workloads.verdict("get_item", reply)
		end,
	},
	{
		name = "scan",
		fn = function()
			return request_json(config, "dynamodb", "DynamoDB_20120810.Scan", "{}")
		end,
		check = function(reply)
			return workloads.verdict("scan", reply)
		end,
	},
}, process.args)
pcall(net.client.request, base .. "/quit")
