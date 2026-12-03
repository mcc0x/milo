local a = rex.args
if rex.session_id ~= a.session or rex.block_id ~= a.caller or a.caller == a.origin then return end
local who = rex.call("server.whoami", {})
local peer = who and who.principal
if not (peer and peer.kind == "peer" and peer.transport == "unix" and peer.uid == a.uid) then return end
local server = rex.call("server.status", {})
if not (server and server.host_id) then return end
local view = rex.session.view{session_id = a.session}
if not (view and view.session_id == a.session) then return end

local reader, origin
for _, window in ipairs(view.windows or {}) do
  if window.window_id == a.tab then
    for _, layer in ipairs(window.layers or {}) do
      for _, block in ipairs(layer.blocks or {}) do
        if block.block_id == a.origin then origin = true end
        if block.block_id == a.caller and layer.kind == "floating"
          and block.host_id == server.host_id and block.flavor == "com.superlogical.terminal.shell" then
          reader = true
        end
      end
    end
    break
  end
end
if not (reader and origin) then return end

local process = rex.call("com.superlogical.terminal.process", {session_id = a.session, block_id = a.caller})
local function ours(p) return p and p.pid == a.pid and p.user_id == a.uid end
if not (process and (ours(process.child) or ours(process.foreground))) then return end
rex.call("block.close", {session_id = a.session, block_id = a.caller, keep_last = true})
