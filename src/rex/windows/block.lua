local session, id = rex.session_id, rex.block_id
if id ~= rex.args.block then return end
local who = rex.call("server.whoami", {})
local peer = who and who.principal
if not (peer and peer.kind == "windows_peer" and peer.transport == "named_pipe" and peer.sid == rex.args.sid) then return end
local server = rex.call("server.status", {})
if not (server and server.pid == tonumber(rex.args.pid) and server.host_id) then return end
local info = rex.session.describe_block{block_id = id}
local block = info and info.block
if not (block and block.block_id == id and block.host_id == server.host_id and block.creator_name == "com.superlogical.terminal") then return end
local process = rex.call("block.method", {session_id = session, block_id = id, method = "process"})
if process and process.child and type(process.child.pid) == "number" then
  print(session .. " " .. process.child.pid)
end
