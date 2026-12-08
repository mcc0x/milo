-- Prints what tests/rex_lab.rs checks on its disposable server, one
-- tab-separated line per session and per window:
--   session <id> <label>
--   window <session id> <window id> <label> <left column's share or -> <pane>...
-- The share is b<bottom row's share> instead when the tab is split top and bottom.
-- A pane is <block id>|<label>|<milo, shell or other>|<directory or ->, in the
-- order the tab lays its panes out. Pass milo=PATH to name the binary under test.
local terminal = "com.superlogical.terminal"
local milo = rex.args and rex.args.milo

local function pane(session_id, block)
  local kind, cwd = "other", nil
  if block.creator_name == terminal then
    local process = rex.call(terminal .. ".process", { session_id = session_id, block_id = block.block_id })
    local child, foreground = process and process.child, process and process.foreground
    local function is_milo(process)
      return process and (process.path == milo or process.invoked_path == milo or process.argv0 == milo)
    end
    -- Rex resumes a program as a job of a new login shell, so it is in the
    -- foreground. On macOS that shell runs under /usr/bin/login.
    local function login_shell(process)
      return process and process.argv0 and process.argv0:sub(1, 1) == "-"
    end
    local resumed = login_shell(child)
    for _, ancestor in ipairs(process and process.ancestors or {}) do
      resumed = resumed or login_shell(ancestor)
    end
    if is_milo(child) then
      kind, cwd = "milo", child.cwd
    elseif is_milo(foreground) and resumed then
      kind, cwd = "milo", foreground.cwd
    elseif foreground and foreground.argv0 and foreground.argv0:sub(1, 1) == "-" then
      kind, cwd = "shell", foreground.cwd
    end
  end
  return table.concat({ block.block_id, block.label or "", kind, cwd or "-" }, "|")
end

local listed = rex.call("session.list")
for _, session in ipairs(listed and listed.sessions or {}) do
  local id = session.session_id
  -- A script started without a session must attach before it can read one.
  rex.session.attach{ session_id = id }
  local view = rex.session.view{ session_id = id }
  print(table.concat({ "session", id, view and view.label or "" }, "\t"))
  for _, window in ipairs(view and view.windows or {}) do
    local fields = { "window", id, window.window_id, window.label or "", "-" }
    for _, layer in ipairs(window.layers or {}) do
      local blocks = {}
      for _, block in ipairs(layer.blocks or {}) do blocks[block.block_id] = block end
      local function walk(node)
        if not node then return end
        if node.block_id and blocks[node.block_id] then
          fields[#fields + 1] = pane(id, blocks[node.block_id])
        end
        local split = node.split
        if split then walk(split.before); walk(split.after) end
      end
      if layer.kind == "tiled" then
        local root = layer.layout and layer.layout.split
        if root and root.direction == "horizontal" then fields[5] = string.format("%.6f", root.ratio) end
        if root and root.direction == "vertical" then fields[5] = string.format("b%.6f", 1 - root.ratio) end
      end
      walk(layer.layout)
    end
    print(table.concat(fields, "\t"))
  end
end
