-- The calls aws is measured and specified with, defined once. Plain Luau that runs unchanged under neoc and under
-- Lute: bench.lua times them through the module, bench.lute.luau through the same SigV4 client written for Lute, and
-- benches/units.rs counts the instructions of the same signing.
--
-- Requests go to bench/server.py, a loopback HTTP/1.1 server with keep-alive that both sides share. It answers
--   POST /  DynamoDB_20120810.GetItem  one item (a few hundred bytes of JSON)
--   POST /  DynamoDB_20120810.Scan     a page of `workloads.scan_items` items (about a mebibyte of JSON)
-- after checking the request's SigV4 signature itself (Python's hashlib and hmac, from the same public example
-- credentials): a request it cannot verify is a 403, which both sides report as an error. `GET /quit` ends it (it also
-- ends after 60 s without a request).
local workloads = {}

-- The AWS documentation's example credentials: public, and good for nothing.
workloads.access_key = "AKIDEXAMPLE"
workloads.secret_key = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY"
workloads.region = "us-east-1"
workloads.timestamp = "20261204T010203Z"

workloads.get_item_body = '{"TableName":"bench","Key":{"id":{"S":"one"}}}'
workloads.scan_items = 4000

-- A signed-body of n bytes of JSON: {"blob":"xxxx..."}.
function workloads.blob_body(n: number): string
	return '{"blob":"' .. string.rep("x", n) .. '"}'
end

-- Small enough that the cost of a call shows, large enough that the cost per byte does.
workloads.sizes = { small = 256, large = 1024 * 1024 }

-- The config for a base URL (`http://127.0.0.1:<port>`).
function workloads.config(base: string)
	return {
		endpoint = base,
		region = workloads.region,
		access_key = workloads.access_key,
		secret_key = workloads.secret_key,
		timeout = 30,
	}
end

-- The config signing alone is timed with: a fixed endpoint, since the host (and its port) is part of what is signed and
-- each side's loopback server has a port of its own.
function workloads.sign_config()
	return workloads.config("http://127.0.0.1:8000")
end

-- What a side reports for a reply, identical on every side that read it right: the harness compares the text of both
-- sides. A reply that is not right is an error here, so that two sides that are both wrong can never agree.
function workloads.verdict(name: string, reply: any): string
	if name == "get_item" then
		local item = reply.Item
		if item == nil or item.id == nil or item.id.S ~= "one" or item.n == nil or item.n.N ~= "42" then
			error("get_item: the reply is not the item the server holds", 2)
		end
		return string.format("get_item id=%s n=%s", item.id.S, item.n.N)
	end
	local count, items = reply.Count, reply.Items
	if count ~= workloads.scan_items or #items ~= workloads.scan_items then
		error(string.format("scan: expected %d items, got Count=%s and %d", workloads.scan_items, tostring(count), #items), 2)
	end
	local last = items[#items]
	return string.format("scan count=%d last=%s", count, last.id.S)
end

-- The server's script, started by `process.run` of either runtime (`@lute/process`) from the folder bench/ is staged
-- in: it waits (at most 10 s) until the server has written its port, and returns the base URL. The server runs on
-- after the call, ends when asked (`/quit`), and ends by itself 60 s after its last request.
function workloads.start(process)
	local script = 'f=$(mktemp); python3 -u server.py > "$f" 2>&1 < /dev/null & i=0; '
		.. 'while [ ! -s "$f" ] && [ "$i" -lt 500 ]; do sleep 0.02; i=$((i+1)); done; cat "$f"; rm -f "$f"'
	local done = process.run({ "sh", "-c", script })
	local port = tonumber(string.match(done.stdout, "^(%d+)\n"))
	assert(port, "the loopback server did not start: " .. done.stdout .. done.stderr)
	return "http://127.0.0.1:" .. port
end

return workloads
