-- With Lua 5.1: lua src/setup/actions_test.lua src/setup/actions.lua
local file = assert(io.open(assert(arg[1]), "r"))
local code = file:read("*a")
file:close()
local prefix = [[
local milo, column_width, outline_share, usage_rows = "/test/bin/milo", 0.2, 0.7, 2
local chosen = { outline = true, history = true, usage = true }
local trial_profile = "v1 l 0.37 0.7 10 huo 110 230000 770000 0"
]]
local terminal = "com.superlogical.terminal"
local shell = { block_id = "block:shell", creator_name = terminal }
local editor = { block_id = "block:editor", creator_name = "editor" }
local outline = { block_id = "block:outline", label = "milo:outline", creator_name = terminal }
local usage = { block_id = "block:usage", label = "milo:usage", creator_name = terminal }
local history = { block_id = "block:history", label = "milo:history", creator_name = terminal }
for _, block in ipairs{ outline, usage, history } do
  block.flavor, block.host_id = terminal .. ".shell", "host:local"
end
local function leaf(block, rect)
  return { block_id = block.block_id, rect = rect or {0, 0, 1, 1} }
end
local function tree(direction, ratio, before, after)
  return { split = { split_id = "split:root", direction = direction, ratio = ratio, before = before, after = after } }
end
local function remove(node, id)
  if not node.split then
    if node.block_id ~= id then return node end
    return
  end
  local split = node.split
  local before, after = remove(split.before, id), remove(split.after, id)
  if not before then return after end
  if not after then return before end
  return tree(split.direction, split.ratio, before, after)
end
local rail = tree("vertical", 0.27, leaf(usage), tree("vertical", 0.4, leaf(history), leaf(outline)))
local work = tree("vertical", 0.6, leaf(shell), leaf(editor))
local tiled = { kind = "tiled", layout = tree("horizontal", 0.68, work, rail), blocks = { shell, editor, usage, history, outline } }
local window = { window_id = "window:work", focused_block_id = shell.block_id, layers = { tiled } }
tiled.layer_id = "layer:main"
local session = { active_window_id = window.window_id, windows = { window }, revision = 1 }
local ctx = { session_id = "session:1", block_id = shell.block_id }
local actions, commands, closed, focus, floats, splits = {}, {}, {}, {}, {}, {}
-- For each close, how long Rex was asked to keep it for Undo Close, or false.
local held = {}
-- What help.all describes: nil when the call fails.
local help_reply, help_calls = nil, 0
local function server_help(fields)
  return { methods = {
    { name = "session.view", input_schema = { type = "object", properties = { undoable_for_secs = {} } } },
    { name = "block.close", input_schema = { type = "object", properties = fields } },
  } }
end
-- Rex Server 1.0.2-preview.1 and later, Rex 1.0.1, and a server before either.
local preview_help = server_help{ session_id = {}, block_id = {}, keep_last = {}, undoable_for_secs = { type = "integer" } }
local stable_help = server_help{ session_id = {}, block_id = {}, keep_last = {}, undoable = { type = "boolean" } }
local older_help = server_help{ session_id = {}, block_id = {}, keep_last = {} }
local sizes, profile_reply = {}, { stdout = "", ok = true }
-- A block's resume records, or false for a Rex that has no such method.
local resume_records = {}
local relabeled = {}
local named, title_reply, rename_reply, rename_error = {}, { ok = true, stdout = "" }, { revision = 2 }, nil
local running = { child = { path = "/test/bin/milo", pid = 80 } }
local processes = { [outline.block_id] = running, [history.block_id] = running, [usage.block_id] = running }
local pick_answer, on_close, on_ps, ps_reply
local args_reply, uid_reply = {}, { ok = true, stdout = "501\n" }
local link_reply, file_reply = { ok = false, stdout = "" }, { ok = true, stdout = "" }
local input_answer, options_reply, task_reply
-- What the stand-in terminal holds and what Milo answers about it, for the output action.
local output = { runs = {}, reads = {} }
rex = {
  action = function(action) actions[action.name] = action.run end,
  exec = function(argv, options)
    if argv[1] == "/bin/ps" then
      if argv[3] == "uid=" then return uid_reply end
      if argv[4] == "args=" then return args_reply[argv[6]] or { ok = false, stdout = "" } end
      if on_ps then on_ps() end
      return ps_reply
    end
    if argv[1] == "/usr/bin/readlink" then return link_reply end
    if argv[1] == "/bin/test" then return file_reply end
    if argv[2] == "output-files" then
      output.runs[#output.runs + 1] = { argv = argv, stdin = options.stdin }
      return argv[3] == "list" and output.listed or output.opened
    end
    commands[#commands + 1] = argv
    if argv[2] == "tab-title" then return title_reply end
    if argv[2] == "task-options" then return options_reply end
    if argv[2] == "task" then return task_reply end
    return argv[3] == "read" and profile_reply or { ok = true, stdout = "" }
  end,
  call = function(name, args)
    if name == terminal .. ".process" then
      local known = processes[args.block_id]
      if known ~= nil then return known or nil end
      if args.block_id ~= shell.block_id then return end
      return { foreground = { argv0 = "editor", cwd = "/unrelated" },
        ancestors = { { argv0 = "-zsh", cwd = "/my project" } } }
    elseif name == terminal .. ".format" or name == terminal .. ".blob_read" then
      output.reads[#output.reads + 1] = { name = name:match("[^.]+$"), block = args.block_id, args = args.args }
      return output[name:match("[^.]+$")](args.args)
    elseif name == terminal .. ".write" then
      error("an action typed into a terminal")
    elseif name == terminal .. ".size" then
      return sizes[args.block_id]
    elseif name == terminal .. ".program_resume_records" then
      local records = resume_records[args.block_id]
      if records == false then error("unknown method " .. name) end
      return { records = records or {} }
    elseif name == "block.close" then
      assert(args.keep_last and args.undoable == nil)
      assert(args.undoable_for_secs == nil or args.undoable_for_secs == 60)
      closed[#closed + 1] = args.block_id
      held[#closed] = args.undoable_for_secs or false
      if on_close then on_close(args.block_id) end
    elseif name == "server.status" then
      return { host_id = "host:local", pid = 4242 }
    elseif name == "help.all" then
      help_calls = help_calls + 1
      return help_reply
    elseif name == "session.create" or name == "session.destroy" or name == "session.set_label" then
      error("an action changed a session through " .. name)
    end
    return {}
  end,
  ui = {
    pick = function(args) return assert(pick_answer, "unexpected picker")(args) end,
    input = function(args) return assert(input_answer, "unexpected question")(args) end,
  },
  session = {
    -- A view is a reading: its revision is the one the session had when it was taken.
    view = function()
      local reading = {}
      for key, value in pairs(session) do reading[key] = value end
      return reading
    end,
    new_split = function(args)
      splits[#splits + 1] = args
      return { block_ids = { "block:trial-history", "block:trial-outline" } }
    end,
    new_layer = function(args)
      floats[#floats + 1] = args
      local ids = { "block:trial-history", "block:trial-outline" }
      if args.layout.label == "milo:peek:outline" then
        local block = { block_id = "block:peek", label = args.layout.label, creator_name = terminal }
        ids = { block.block_id }
        table.insert(window.layers, { kind = "floating", layer_id = "layer:peek", blocks = { block } })
        window.focused_block_id = block.block_id
      end
      return { block_ids = ids }
    end,
    raise_layer = function() return {} end,
    focus_block = function(args) focus[#focus + 1] = args.block_id; return {} end,
    set_block_label = function(args) relabeled[#relabeled + 1] = args; return {} end,
    set_label = function(args)
      named[#named + 1] = args
      return rename_reply, rename_error
    end,
  },
  layout = {
    block = function(block) return block end,
    vertical = function(ratio, before, after) return { ratio = ratio, before = before, after = after } end,
  },
}
assert(loadstring(prefix .. code))()

-- Rex for Mac runs an action on the Mac even when its session is on another
-- host, and names that host's server in the context. With rex.exec.session an
-- action runs that host's own Milo; without it, or without a Milo there that
-- matches this one, every action refuses before it reads, asks, makes or
-- closes anything there.
local reached = { call = rex.call, exec = rex.exec, ui = rex.ui, session = rex.session }
local function reach() error("an action reached Rex for a session on another host") end
local nothing = setmetatable({}, { __index = function() return reach end })
local function refused_everywhere(message)
  local count = 0
  for name, run in pairs(actions) do
    for _, server in ipairs{ "ssh://studio", { host_id = "host:remote" } } do
      local done, err = pcall(run, { session_id = ctx.session_id, block_id = ctx.block_id, server = server },
        { scope = "global", choice = "src/disk.rs", agent = "claude", worktree = "/my project", prompt = "x" })
      assert(not done and err == message, name .. ": " .. tostring(err))
    end
    count = count + 1
  end
  assert(count == 16, count .. " actions")
end

-- Rex 1.0.1 has rex.exec and rex.exec.start, but no rex.exec.session.
do
  rex.call, rex.exec, rex.ui, rex.session = reach, reach, nothing, nothing
  local old_rex = "This session is on another Rex host, and this computer's Rex cannot run Milo there, so Milo did "
    .. "nothing. Update Rex on this computer to use Milo's actions in sessions on other hosts."
  refused_everywhere(old_rex)
  rex.exec = setmetatable({ start = reach }, { __call = reach })
  refused_everywhere(old_rex)
  rex.call, rex.exec, rex.ui, rex.session = reached.call, reached.exec, reached.ui, reached.session
end

-- A stand-in for the other host, which Rex reaches with rex.exec.session.
-- `there` lists every command run there. On this computer the only command
-- an action may run for it is this computer's Milo, asked for its version.
local studio_milo = "/studio/bin/milo"
-- `studio.before_ready` is printed there before the first answer of its Milo,
-- `studio.before` before each later one, and `studio.slow` makes the first
-- answer take longer than the action waits.
local studio = { installed = true, version = "9.9.9", helpers = {} }
local there = {}
local function hexed(text)
  if text == "" then return "-" end
  return (text:gsub(".", function(c) return ("%02x"):format(c:byte()) end))
end
local answer_there
-- Rex returns at most `max_bytes` of the output, from its start. Every command run there asks for a limit.
local function run_there(argv, options)
  options = options or {}
  there[#there + 1] = { argv = argv, options = options }
  assert(type(options.max_bytes) == "number" and options.max_bytes > 0, "no max_bytes for " .. tostring(argv[1]))
  local reply = answer_there(argv, options)
  local before = argv[2] == "host-call" and reply.output ~= "" and (#argv == 3 and studio.before_ready or #argv > 3 and studio.before)
  if before then reply.output = before .. reply.output end
  if #reply.output > options.max_bytes then reply.output, reply.truncated = reply.output:sub(1, options.max_bytes), true end
  return reply
end
function answer_there(argv, options)
  -- A terminal shows what was printed without its last newline, and tabs as spaces.
  if argv[1] == "/bin/ps" then return { code = 0, ok = true, output = (ps_reply.stdout:gsub("\n$", "")) } end
  if (argv[1] ~= "milo" and argv[1] ~= studio_milo) or not studio.installed then
    return { code = 127, ok = false, output = "rex-run: 1: exec: " .. argv[1] .. ": not found" }
  end
  assert(argv[2] == "host-call")
  if argv[3] ~= studio.version then return { code = 1, ok = false, output = "milo-host version " .. studio.version } end
  if #argv == 3 then
    if studio.slow then return { code = -1, ok = false, output = "", timed_out = true } end
    return { code = 0, ok = true, output = "Last login: today\nmilo-host ready " .. hexed(studio.path or studio_milo) }
  end
  assert(argv[1] == studio_milo, "a helper ran from the search path, not from the Milo that answered")
  local out, err, code = assert(studio.helpers[argv[4]], argv[4])(argv, options)
  if code == "timeout" then return { code = -1, ok = false, output = "", timed_out = true } end
  if code == "garbled" then return { code = 0, ok = true, output = "milo-host done 0 6\t1 -" } end
  return { code = 0, ok = true, output = "milo-host done " .. (code or 0) .. " " .. hexed(out or "") .. " " .. hexed(err or "") }
end
local function on_studio()
  rex.exec = setmetatable({ session = run_there }, { __call = function(_, argv)
    if argv[1] == "/test/bin/milo" and argv[2] == "--version" and #argv == 2 then
      return { ok = true, stdout = "milo 9.9.9\n" }
    end
    error("an action ran " .. tostring(argv[1]) .. " on this computer for a session on another host")
  end })
  return function() rex.exec = reached.exec end
end
local remote = { session_id = ctx.session_id, block_id = ctx.block_id, server = "studio" }

-- Without a Milo there, or with another version of it, nothing is run but the question.
do
  local back = on_studio()
  rex.call, rex.ui, rex.session = reach, nothing, nothing
  local no_milo = "This session is on another Rex host where Milo could not run milo 9.9.9, so Milo did nothing. "
    .. "Install milo 9.9.9 on that host, on the search path of its login shell."
  studio.installed = false
  refused_everywhere(no_milo)
  assert(#there == 32)
  for _, ran in ipairs(there) do
    assert(#ran.argv == 3 and ran.argv[1] == "milo" and ran.argv[2] == "host-call" and ran.argv[3] == "9.9.9")
    assert(ran.options.env == nil and ran.options.block == nil and ran.options.cwd == nil)
  end
  studio.installed = true
  studio.version = "1.4.0"
  refused_everywhere("This session is on another Rex host whose Milo is 1.4.0, so Milo did nothing. "
    .. "Install milo 9.9.9 there, the version this computer has.")
  -- What the other host says is shown only as a plain version word.
  studio.version = "1.4.0\27]52;c;aGk=\7"
  refused_everywhere(no_milo)
  -- A Milo there must name its own file in full.
  studio.version = "9.9.9"
  for _, path in ipairs{ "milo", "/studio/bin/mi\nlo", "" } do
    studio.path = path
    refused_everywhere(no_milo)
  end
  studio.path = nil
  -- A host that does not answer in time is not told to install Milo.
  studio.slow = true
  refused_everywhere("This session is on another Rex host that did not answer in time, so Milo did nothing. Try again.")
  studio.slow = nil
  -- A long line before the first answer is not read: a slow pattern on it once kept Rex busy for half a minute.
  studio.before_ready = string.rep("x", 120000) .. "\n"
  local began = os.clock()
  refused_everywhere("Milo on this session's host gave an answer Milo could not read, so Milo did nothing.")
  assert(os.clock() - began < 2, "reading a long line took " .. (os.clock() - began) .. " seconds")
  studio.before_ready = nil
  rex.call, rex.ui, rex.session = reached.call, reached.ui, reached.session
  back()
end

-- With a Milo there of this version, every command runs there, with that
-- host's Milo and that host's own folders, and every pane starts that Milo.
do
  local back = on_studio()
  local before = { splits = #splits, floats = #floats, closed = #closed, focus = #focus, named = #named, help_calls = help_calls }
  local helpers = studio.helpers
  local function last(kind)
    for i = #there, 1, -1 do
      if there[i].argv[4] == kind then return there[i] end
    end
  end
  local function each_command(node, found)
    if node.options then
      found[#found + 1] = node.options.command
    else
      each_command(node.before, found)
      each_command(node.after, found)
    end
    return found
  end
  helpers["layout-profile"] = function(argv)
    if argv[5] == "read" then return "" end
    if argv[5] == "worktree" then return "", "milo: not a worktree", 1 end
    return ""
  end

  -- A new sidebar reads that host's saved layout and runs that host's Milo in each pane.
  local saved_layout, saved_blocks = tiled.layout, tiled.blocks
  tiled.layout = tree("vertical", 0.6, leaf(shell, {0, 0, 1, 0.6}), leaf(editor))
  tiled.blocks = { shell, editor }
  actions.milo_layout(remote)
  local read = last("layout-profile")
  assert(read.argv[1] == studio_milo and read.argv[5] == "read" and read.argv[6] == "/my project" and #read.argv == 6)
  assert(read.options.timeout == 5 and read.options.env == nil)
  local made = each_command(splits[#splits].layout, {})
  assert(#made == 3)
  for _, command in ipairs(made) do assert(command[1] == studio_milo and command[2]) end
  -- Choose Panes ticks the panes that host's saved layout has, read with that host's Milo.
  local reads = #there
  pick_answer = function() return nil, "cancelled" end
  actions.milo_choose_panes(remote)
  pick_answer = nil
  read = last("layout-profile")
  assert(#there > reads and read.argv[1] == studio_milo and read.argv[5] == "read" and read.argv[6] == "/my project")
  assert(#splits == before.splits + 1)
  tiled.layout, tiled.blocks = saved_layout, saved_blocks

  -- A sidebar whose panes run this computer's Milo is not that host's: nothing is closed or added.
  local done, err = pcall(actions.milo_layout, remote)
  assert(not done and err:find("Milo could not verify what is running in this sidebar", 1, true), tostring(err))
  running.child.path = studio_milo
  actions.milo_layout(remote)
  running.child.path = "/test/bin/milo"
  assert(#splits == before.splits + 1 and #closed == before.closed)

  -- Peek Outline and the Reader tab lists start that host's Milo.
  actions.milo_peek_outline(remote)
  local peeked = floats[#floats].layout.options
  assert(peeked.command[1] == studio_milo and peeked.command[2] == "outline" and peeked.cwd == "/my project")
  actions.milo_close_peek(remote)
  assert(#closed == before.closed + 1 and closed[#closed] == "block:peek")
  window.layers[2] = nil
  actions.milo_reopen_tabs(remote)
  local tabs = floats[#floats].layout.options
  assert(tabs.command[1] == studio_milo and tabs.command[2] == "tabs" and tabs.command[3] == "--last")

  -- Naming a session asks that host's Milo, and passes on only a line of plain text from it.
  helpers["tab-title"] = function() return "studio project\n" end
  assert(actions.milo_name_session(remote) == "Named this session studio project.")
  assert(named[#named].label == "studio project" and last("tab-title").argv[5] == "name")
  for _, said in ipairs({ "studio\27]52;c;aGk=\7\n", "studio\rproject\n", string.rep("x", 201) .. "\n" }) do
    helpers["tab-title"] = function() return said end
    done = pcall(actions.milo_name_session, remote)
    assert(not done and named[#named].label == "studio project", said)
  end
  helpers["tab-title"] = function() return "", "milo: Not in a Git project\27[31m\tred\nmore", 1 end
  done, err = pcall(actions.milo_name_session, remote)
  assert(not done and err == "milo: Not in a Git project[31mred", tostring(err))
  helpers["tab-title"] = function() return "", "", "garbled" end
  done, err = pcall(actions.milo_name_session, remote)
  assert(not done and err == "Milo on this session's host gave an answer Milo could not read.", tostring(err))
  -- What it says is cut to a line of 240 bytes before anything else, never inside a character.
  helpers["tab-title"] = function() return "", string.rep(" ", 4000) .. "x", 1 end
  done, err = pcall(actions.milo_name_session, remote)
  assert(not done and err == "Could not name this session.", tostring(err))
  helpers["tab-title"] = function() return "", " " .. string.rep("é", 200), 1 end
  done, err = pcall(actions.milo_name_session, remote)
  assert(not done and err == string.rep("é", 119) .. "…", tostring(err))
  -- A long line before a helper's answer is passed over, as a login message is, and quickly.
  helpers["tab-title"] = function() return "studio project\n" end
  studio.before = string.rep("x", 120000) .. "\n"
  local began = os.clock()
  assert(actions.milo_name_session(remote) == "Named this session studio project.")
  assert(os.clock() - began < 2, "reading a long line took " .. (os.clock() - began) .. " seconds")
  assert(last("tab-title").options.max_bytes < 1024 * 1024)
  -- Output longer than any helper's answer is not read at all.
  studio.before = string.rep("x", 1024 * 1024) .. "\n"
  done, err = pcall(actions.milo_name_session, remote)
  assert(not done and err == "Milo on this session's host gave an answer Milo could not read, so Milo did nothing.",
    tostring(err))
  studio.before = nil
  -- So is a helper's output, or what it says, longer than any helper's.
  helpers["tab-title"] = function() return string.rep("x", 256 * 1024 + 1) end
  done, err = pcall(actions.milo_name_session, remote)
  assert(not done and err == "Milo on this session's host gave an answer Milo could not read.", tostring(err))
  helpers["tab-title"] = function() return "", string.rep("x", 4 * 1024 + 1), 1 end
  done, err = pcall(actions.milo_name_session, remote)
  assert(not done and err == "Milo on this session's host gave an answer Milo could not read.", tostring(err))

  -- A layout is remembered by that host's Milo, which is asked whether the folder is a worktree there.
  assert(actions.milo_remember_layout(remote, { scope = "global" }) == "Milo layout remembered.")
  local saved = last("layout-profile")
  assert(saved.argv[5] == "save" and saved.argv[6] == "global" and saved.argv[7] == "/my project")
  assert(saved.argv[8]:match("^v1 r "))
  pick_answer = function(prompt)
    assert(#prompt.items == 1 and prompt.items[1].id == "global")
    return nil, "cancelled"
  end
  assert(actions.milo_remember_layout(remote, {}) == nil and last("layout-profile").argv[5] == "worktree")
  pick_answer = nil

  -- A task starts on that host, with each answer an argument of its own.
  helpers["task-options"] = function(argv)
    assert(argv[5] == "/my project")
    return "agent claude Claude Code\n"
  end
  helpers.task = function(argv)
    assert(argv[5] == "new")
    return "worktree /studio/work tree\nsession session:0a-1b\n"
  end
  local started = actions.milo_new_agent_task(remote, { agent = "claude", worktree = "/my project", prompt = "x" })
  assert(started.worktree == "/studio/work tree" and started.session_id == "session:0a-1b")
  local task = last("task")
  local expected = { studio_milo, "host-call", "9.9.9", "task", "new", "--project", "/my project", "--agent", "claude",
    "--worktree", "/my project", "--prompt", "x" }
  assert(#task.argv == #expected and task.options.timeout == 23)
  for i, word in ipairs(expected) do assert(task.argv[i] == word, i .. ": " .. tostring(task.argv[i])) end
  helpers.task = function() return nil, nil, "timeout" end
  done, err = pcall(actions.milo_new_agent_task, remote, { agent = "claude", worktree = "/my project", prompt = "x" })
  assert(not done and err:find("Milo did not finish in time", 1, true), tostring(err))

  -- Closing Milo's panes needs nothing of that host's Milo but its answer.
  local asked = #there
  actions.milo_close(remote)
  assert(#closed == before.closed + 4 and #there == asked + 1)

  -- Nothing of this computer's reached that host: no path of it, and no setting of it.
  for _, ran in ipairs(there) do
    for _, word in ipairs(ran.argv) do assert(not word:find("/test/", 1, true), word) end
    assert(ran.options.env == nil or (ran.options.env.XDG_CONFIG_HOME == nil and ran.options.env.XDG_STATE_HOME == nil))
  end
  for i = #splits, before.splits + 1, -1 do splits[i] = nil end
  for i = #floats, before.floats + 1, -1 do floats[i] = nil end
  for i = #closed, before.closed + 1, -1 do closed[i], held[i] = nil, nil end
  for i = #focus, before.focus + 1, -1 do focus[i] = nil end
  for i = #named, before.named + 1, -1 do named[i] = nil end
  for i = #commands, 1, -1 do commands[i] = nil end
  help_calls = before.help_calls
  back()
end

-- What a question does for each reason Rex gives when it gets no answer.
-- `ask` runs the action with that reason, and Rex's detail for a failure, as
-- the reply to its question, and returns what pcall does. A prompt that was
-- closed and one nobody answered in time both end the action with no error;
-- only a missing app is told to connect one.
local function unanswered(ask, no_app)
  for _, reason in ipairs{ "cancelled", "timeout" } do
    local done, result = ask(reason)
    assert(done and result == nil, reason .. ": " .. tostring(result))
  end
  local said = {
    no_client = no_app,
    busy = "A Rex app is already showing another question. Answer or close it, then try again.",
    unsupported = "No connected Rex app can show this question. If a Rex app is open, update it. " .. no_app,
    failed = "Rex could not show this question: The prompt could not be drawn.",
    later_reason = "Rex could not show this question: later_reason.",
  }
  for reason, message in pairs(said) do
    local done, err = ask(reason, reason == "failed" and "The prompt could not be drawn.\nmore" or nil)
    -- The caller's own message may go on to say what to do without an app.
    assert(not done and (err == message or (reason == "no_client" or reason == "unsupported")
      and err:find(message, 1, true) == 1), reason .. ": " .. tostring(err))
  end
  local done, err = ask("failed")
  assert(not done and err == "Rex could not show this question.", tostring(err))
end
local function no_pick(reason, detail)
  return function() return nil, reason, detail end
end

-- Commit geometry, not Rex IDs or unrelated work-area dimensions.
actions.milo_remember_layout(ctx, { scope = "worktree" })
local argv = commands[1]
assert(argv[2] == "layout-profile" and argv[3] == "save" and argv[4] == "worktree" and argv[5] == "/my project")
assert(argv[6] == "v1 r 0.320000 0.7 2 uho 111 438000 292000 270000")
actions.milo_reset_layout(ctx, { scope = "worktree" })
assert(commands[2][3] == "reset" and commands[2][4] == "worktree")

-- Without a scope both actions ask for one, and save nothing when the question gets no answer.
for _, name in ipairs{ "milo_remember_layout", "milo_reset_layout" } do
  unanswered(function(reason, detail)
    pick_answer = no_pick(reason, detail)
    local done, result = pcall(actions[name], ctx, {})
    -- Asking whether the folder is a worktree is the only command run.
    local last = table.remove(commands)
    assert(last[3] == "worktree" and #commands == 2)
    return done, result
  end, "Choose a scope with a connected Rex app, or pass scope explicitly.")
end
pick_answer = nil

-- A user block mixed into the rail must be refused visibly without writing.
tiled.layout = tree("horizontal", 0.68, leaf(shell), tree("vertical", 0.7, rail, leaf(editor)))
local ok, why = pcall(actions.milo_remember_layout, ctx, { scope = "global" })
assert(not ok and why:match("separate from other panes") and #commands == 2)
tiled.layout = tree("horizontal", 0.68, work, rail)

-- Peek from a rail pane: preview splits beside the shell, dismiss returns to the rail.
ctx.block_id = outline.block_id
actions.milo_peek_outline(ctx)
assert(#floats == 1 and floats[1].focus and floats[1].layout.options.command[3] == "--peek-origin")
local peek_command = floats[1].layout.options.command
assert(peek_command[4] == outline.block_id and peek_command[5] == "--shell" and peek_command[6] == shell.block_id)
assert(floats[1].layout.options.cwd == "/my project")
actions.milo_peek_outline(ctx)
assert(#floats == 1 and focus[1] == "block:peek")
actions.milo_close_peek(ctx)
assert(#closed == 1 and closed[1] == "block:peek" and focus[2] == outline.block_id)
assert(held[1] == false and help_calls == 0) -- Dismissing a peek is never kept for Undo Close.
ctx.block_id = shell.block_id
window.layers[2] = nil

-- The tab lists open floating in the shell's project, and the last tabs straight at their preview.
actions.milo_reopen_tabs(ctx)
actions.milo_tab_sets(ctx)
local last_tabs, tab_sets = floats[2].layout.options, floats[3].layout.options
assert(#floats == 3 and floats[2].focus and floats[2].window_id == window.window_id)
assert(last_tabs.command[1] == "/test/bin/milo" and last_tabs.command[2] == "tabs" and last_tabs.command[3] == "--last")
assert(#tab_sets.command == 2 and tab_sets.command[2] == "tabs")
assert(last_tabs.cwd == "/my project" and tab_sets.cwd == "/my project" and last_tabs.shell == "none")
ok, why = pcall(actions.milo_reopen_tabs, { session_id = "session:1", block_id = "block:nowhere" })
assert(not ok and why == "Could not find this Rex tab." and #floats == 3)
floats = { floats[1] }

local function probe(args, profile)
  rex.args, rex.session_id, rex.block_id = args, ctx.session_id, ctx.block_id
  local output, saved_print = nil, print
  print = function(s) output = s end
  local declarations = profile and prefix .. "local trial_profile = " .. string.format("%q", profile) .. "\n" or prefix
  assert(loadstring(declarations .. code))()
  print = saved_print
  return output
end

-- Doctor reads the caller's tab and measured geometry without changing it.
local saved_rail, saved_blocks = tiled.layout, tiled.blocks
local doctor_args = { milo_operation = "doctor", caller = shell.block_id }
local function observe(profile)
  return probe(doctor_args, profile or "v1 r 0.32 0.7 2 ohu 101")
end
local function sidebar(share)
  return tree("horizontal", 0.68, leaf(shell),
    tree("vertical", share, leaf(usage, {0.68, 0, 0.32, share}), leaf(outline)))
end
tiled.layout, tiled.blocks = sidebar(0.05), { shell, usage, outline }
sizes[shell.block_id] = { rows = 40, columns = 80, owner = "client:1" }
sizes[usage.block_id] = { rows = 3, columns = 22, owner = "client:1" }
assert(observe() == "ok r 0.32 3 2 ok none") -- One row of rounding.
sizes[usage.block_id].rows = 5
assert(observe() == "ok r 0.32 5 2 ok none") -- A different font, same divider.
tiled.layout = sidebar(0.25)
sizes[usage.block_id].rows = 10
assert(observe() == "ok r 0.32 10 2 different none")
assert(observe("v1 r 0.32 0.7 2 ohu 101 750000 0 250000") == "ok r 0.32 10 10 ok none")
sizes[shell.block_id], sizes[usage.block_id] = nil, { rows = 24 }
assert(observe() == "ok r 0.32 - - ok none") -- The fallback PTY dimensions aren't live.
-- Doctor says what a server restart would do to the panes.
local trusted = { { chosen = true, trusted = true, rule = "milo" } }
resume_records[usage.block_id], resume_records[outline.block_id] = trusted, trusted
assert(observe() == "ok r 0.32 - - ok trusted")
resume_records[outline.block_id] = { { chosen = false, trusted = true }, { chosen = true, untrusted_reason = "no_rule" } }
assert(observe() == "ok r 0.32 - - ok no_rule")
resume_records[outline.block_id] = { { chosen = true, untrusted_reason = "not a reason" } }
assert(observe() == "ok r 0.32 - - ok untrusted")
resume_records[outline.block_id] = {}
assert(observe() == "ok r 0.32 - - ok none")
resume_records[usage.block_id] = false
assert(observe() == "ok r 0.32 - - ok -")
resume_records = {}
window.zoomed_block_id = shell.block_id
assert(observe() == "zoomed")
window.zoomed_block_id = nil
doctor_args.caller = "shell"
assert(observe() == "no_tab")
doctor_args.caller = shell.block_id
session.windows[2] = { window_id = "window:elsewhere", layers = {{ kind = "tiled", layout = tiled.layout,
  blocks = { usage, outline } }} }
session.active_window_id = "window:elsewhere"
window.layers[1] = { kind = "tiled", layout = leaf(shell), blocks = { shell } }
assert(observe() == "no_rail") -- The rail in the active tab does not count.
window.layers[1] = tiled
session.active_window_id, session.windows[2] = window.window_id, nil
assert(#commands == 2 and #splits == 0 and #closed == 1 and #floats == 1 and #focus == 2)
tiled.layout, tiled.blocks, sizes[usage.block_id] = saved_rail, saved_blocks, nil

-- An existing rail is safe: trial appears separately without moving or closing it.
assert(probe{ milo_operation = "trial" } == "ok window:work floating history=block:trial-history outline=block:trial-outline")
assert(#floats == 2 and #splits == 0 and not floats[2].focus)
assert(floats[2].bounds[1] == 0 and floats[2].bounds[3] == 0.37)
assert(floats[2].layout.before.label == "milo:trial:history" and math.abs(floats[2].layout.ratio - 0.77) < 0.000001)

-- Undo honors the original window and exact IDs: it never closes the actual outline,
-- a user shell added to the preview, or a trial block the user moved to another tab.
window.layers[2] = { kind = "floating", blocks = {
  { block_id = "block:trial-history", creator_name = terminal, label = "milo:trial:history" },
  { block_id = "block:new-shell", creator_name = terminal },
} }
session.windows[2] = { window_id = "window:elsewhere", layers = {{ kind = "tiled", blocks = {
  { block_id = "block:trial-outline", creator_name = terminal, label = "milo:trial:outline" },
} }} }
assert(probe{ milo_operation = "undo", window = "window:work", history = "block:trial-history", outline = "block:trial-outline" } == "ok")
assert(#closed == 2 and closed[2] == "block:trial-history" and held[2] == false)

-- On a pristine tab, Try can place the full draft without taking keyboard focus.
window.layers[2] = nil
tiled.layout, tiled.blocks = leaf(shell), { shell }
assert(probe{ milo_operation = "trial" } == "ok window:work tiled history=block:trial-history outline=block:trial-outline")
assert(#splits == 1 and splits[1].anchor_id == shell.block_id and not splits[1].focus)

-- Saving promotes only trial panes still in their original tab.
assert(splits[1].layout.before.label == "milo:trial:history")
tiled.blocks[2] = { block_id = "block:trial-history", creator_name = terminal, label = "milo:trial:history" }
assert(probe{ milo_operation = "keep", window = "window:work", history = "block:trial-history", outline = "block:trial-outline" } == "ok")
assert(#relabeled == 1 and relabeled[1].block_id == "block:trial-history" and relabeled[1].label == "milo:history")

local function near(a, b)
  assert(math.abs(a - b) < 0.000001, a .. " should be near " .. b)
end

-- The shell fills only 60% of the tab. Its 48 rows imply an 80-row tab.
tiled.layout = tree("vertical", 0.6, leaf(shell, {0, 0, 1, 0.6}), leaf(editor))
tiled.blocks = { shell, editor }
sizes[shell.block_id] = { owner = "client:one", columns = 100, rows = 48 }
actions.milo_layout(ctx)
local made = splits[#splits]
assert(made.direction == "horizontal" and made.layout.after.label == usage.label)
near(1 - made.layout.ratio, 2 / 80)

-- Configured rows and captured resize proportions are intentional overrides.
profile_reply.stdout = "v1 l 0.20 0.70 10 ohu 111"
actions.milo_layout(ctx)
near(1 - splits[#splits].layout.ratio, 10 / 80)
profile_reply.stdout = "v1 l 0.20 0.70 10 ohu 111 400000 250000 350000"
actions.milo_layout(ctx)
near(1 - splits[#splits].layout.ratio, 0.35)
profile_reply.stdout = ""

-- An unsized tab uses the compact nominal estimate, not a 15% strip.
sizes[shell.block_id] = nil
actions.milo_layout(ctx)
near(1 - splits[#splits].layout.ratio, 2 / 35)

-- Add Usage splits the real adjacent pane, even if it was resized.
local resized = tree("vertical", 0.8, leaf(outline), leaf(history))
tiled.layout = tree("horizontal", 0.8, leaf(shell), resized)
tiled.blocks = { shell, outline, history }
sizes[shell.block_id] = { owner = "client:one", columns = 100, rows = 80 }
actions.milo_usage(ctx)
made = splits[#splits]
assert(made.direction == "vertical" and made.anchor_id == history.block_id and made.layout.label == usage.label)
near((1 - made.ratio) * 0.2, 2 / 80)

-- A pane that comes back takes its room from the neighbour that was left
-- with it, not from a Usage strip that is only as tall as it should be.
tiled.layout = tree("horizontal", 0.8, leaf(shell), tree("vertical", 0.96, leaf(outline), leaf(usage)))
tiled.blocks = { shell, outline, usage }
sizes[shell.block_id] = { owner = "client:one", columns = 100, rows = 50 }
actions.milo_history(ctx)
made = splits[#splits]
assert(made.direction == "vertical" and made.anchor_id == outline.block_id and made.side == "after")
assert(made.layout.label == history.label)
near(made.ratio, 0.7)

-- A headless tab can still have an explicit terminal size without a client owner.
tiled.layout, tiled.blocks = leaf(shell), { shell }
sizes[shell.block_id] = { columns = 80, rows = 12 }
actions.milo_layout(ctx)
near(1 - splits[#splits].layout.ratio, 2 / 12)

-- On a tab without a rail, Add Usage creates the sole pane in a side rail.
actions.milo_usage(ctx)
made = splits[#splits]
assert(made.direction == "horizontal" and made.layout.label == usage.label)
near(made.ratio, 0.2)

-- Choose Panes asks once, with every pane ticked as the tab shows it, or as
-- the saved layout has it when the tab has no rail.
local asked_panes
local function answer_panes(answer)
  pick_answer = function(prompt)
    asked_panes = prompt
    assert(prompt.multiple == true and prompt.confirm == "Show" and prompt.title == "Milo panes in this tab")
    assert(#prompt.items == 3 and prompt.items[1].id == "outline" and prompt.items[2].id == "history"
      and prompt.items[3].id == "usage")
    if type(answer) == "function" then return answer(prompt) end
    return answer
  end
end
local function ticked()
  local on = {}
  for _, item in ipairs(asked_panes.items) do
    if item.selected then on[#on + 1] = item.id end
  end
  return table.concat(on, ",")
end
local close_before, split_before = #closed, #splits
-- Closing a pane takes it out of the tab, as Rex does.
on_close = function(id)
  tiled.layout = remove(tiled.layout, id)
  for i, block in ipairs(tiled.blocks) do
    if block.block_id == id then table.remove(tiled.blocks, i); break end
  end
end
profile_reply.stdout = "v1 l 0.20 0.70 2 ohu 101"
answer_panes(function() return nil, "cancelled" end)
actions.milo_choose_panes(ctx)
assert(ticked() == "outline,usage" and #closed == close_before and #splits == split_before)
answer_panes{ "history", "usage" }
actions.milo_choose_panes(ctx)
made = splits[#splits]
assert(#splits == split_before + 1 and #closed == close_before and made.direction == "horizontal")
assert(made.layout.before.label == history.label and made.layout.after.label == usage.label)
profile_reply.stdout = ""
-- Nothing ticked on a tab without a rail changes nothing.
answer_panes{}
actions.milo_choose_panes(ctx)
assert(#splits == split_before + 1 and #closed == close_before)

-- In a rail, unticked panes close and ticked ones that are missing are added
-- in the saved order. Panes that stay are left where they are.
local full_rail = tree("horizontal", 0.8, leaf(shell),
  tree("vertical", 0.6, leaf(outline), tree("vertical", 0.8, leaf(history), leaf(usage))))
tiled.layout, tiled.blocks = full_rail, { shell, outline, history, usage }
answer_panes{ "outline" }
-- The person asked for those panes to close, so Undo Close can bring them back.
help_reply = preview_help
actions.milo_choose_panes(ctx)
-- A fresh load forgets the server's answer, so later closes ask for it again.
help_reply, rex.args = nil, nil
assert(loadstring(prefix .. code))()
assert(ticked() == "outline,history,usage")
assert(#closed == close_before + 2 and closed[close_before + 1] == history.block_id
  and closed[close_before + 2] == usage.block_id and #splits == split_before + 1)
assert(held[close_before + 1] == 60 and held[close_before + 2] == 60)
close_before = #closed
tiled.layout = tree("horizontal", 0.8, leaf(shell), tree("vertical", 0.96, leaf(outline), leaf(usage)))
tiled.blocks = { shell, outline, usage }
answer_panes{ "outline", "history", "usage" }
actions.milo_choose_panes(ctx)
made = splits[#splits]
assert(ticked() == "outline,usage" and #closed == close_before and #splits == split_before + 2)
assert(made.direction == "vertical" and made.anchor_id == outline.block_id and made.layout.label == history.label)
-- Every pane unticked closes the rail.
answer_panes{}
actions.milo_choose_panes(ctx)
assert(#closed == close_before + 2 and closed[close_before + 1] == outline.block_id and #splits == split_before + 2)
close_before = #closed

-- A single id instead of a list leaves unknown which panes to keep, so
-- nothing closes and nothing is added.
answer_panes("history")
ok, why = pcall(actions.milo_choose_panes, ctx)
assert(not ok and why == "That pane was not offered." and #closed == close_before and #splits == split_before + 2)
split_before = #splits

-- A pane that stops running Milo while the question is open, for example
-- after the person quits it and types into the shell, is not closed.
tiled.layout = tree("horizontal", 0.8, leaf(shell), tree("vertical", 0.96, leaf(outline), leaf(usage)))
tiled.blocks = { shell, outline, usage }
local kept_usage = processes[usage.block_id]
answer_panes(function()
  processes[usage.block_id] = nil
  return { "outline" }
end)
ok, why = pcall(actions.milo_choose_panes, ctx)
assert(not ok and why:find("could not verify what is running", 1, true), tostring(why))
assert(#closed == close_before and #splits == split_before)
processes[usage.block_id] = kept_usage

-- An answer it did not offer, or a rail that changed while the question was
-- open, closes and adds nothing.
answer_panes{ "outline", "shell" }
ok, why = pcall(actions.milo_choose_panes, ctx)
assert(not ok and why == "That pane was not offered.")
answer_panes(function()
  tiled.layout = tree("horizontal", 0.7, leaf(shell), tree("vertical", 0.96, leaf(outline), leaf(usage)))
  return { "outline" }
end)
ok, why = pcall(actions.milo_choose_panes, ctx)
assert(not ok and why == "The Milo rail changed; try again." and #closed == close_before and #splits == split_before)
unanswered(function(reason, detail)
  pick_answer = no_pick(reason, detail)
  local done, result = pcall(actions.milo_choose_panes, ctx)
  assert(#closed == close_before and #splits == split_before)
  return done, result
end, "Choose panes in a connected Rex app, or pass panes.")

-- `panes` answers without a question, so a key or `rex do` can choose them;
-- a Rex without prompts is told to add panes one at a time instead.
local picker = rex.ui.pick
rex.ui.pick = nil
ok, why = pcall(actions.milo_choose_panes, ctx, {})
assert(not ok and why:find("Add the Outline, Add the History or Add the Usage instead", 1, true))
actions.milo_choose_panes(ctx, { panes = "usage" })
assert(#closed == close_before + 1 and closed[#closed] == outline.block_id and #splits == split_before)
ok, why = pcall(actions.milo_choose_panes, ctx, { panes = "outline,files" })
assert(not ok and why == "Choose panes from outline, history and usage." and #closed == close_before + 1)
rex.ui.pick, pick_answer, on_close = picker, nil, nil

-- A rail below the shell, as on a phone, spans the tab's width. Its size is a
-- share of the tab's height, and Usage's rows are counted in the rail's rows.
tiled.layout, tiled.blocks = leaf(shell), { shell }
sizes[shell.block_id] = { owner = "client:phone", columns = 45, rows = 30 }
profile_reply.stdout = "v1 b 0.40 0.70 2 ohu 101"
actions.milo_layout(ctx)
made = splits[#splits]
assert(made.direction == "vertical" and made.anchor_id == shell.block_id and made.side == "after")
near(made.ratio, 0.6)
assert(made.layout.before.label == outline.label and made.layout.after.label == usage.label)
near(1 - made.layout.ratio, 2 / 12)
-- Before any client measures the tab, the rail has its share of the 35 rows
-- that setup's preview assumes, as the preview shows it.
sizes[shell.block_id] = nil
actions.milo_layout(ctx)
near(1 - splits[#splits].layout.ratio, 2 / 14)
sizes[shell.block_id] = { owner = "client:phone", columns = 45, rows = 30 }
profile_reply.stdout = "v1 b 0.40 0.70 2 ohu 100"
actions.milo_layout(ctx)
assert(splits[#splits].layout.label == outline.label and splits[#splits].direction == "vertical")

-- That rail is read back as below, and a stack above the shell is not a rail.
local below = tree("vertical", 0.6, leaf(shell, {0, 0, 1, 0.6}),
  tree("vertical", 0.7, leaf(outline, {0, 0.6, 1, 0.28}), leaf(history, {0, 0.88, 1, 0.12})))
tiled.layout, tiled.blocks = below, { shell, outline, history }
assert(probe{ milo_operation = "capture" } == "ok v1 b 0.400000 0.7 2 ohu 110 700000 300000 0")
tiled.layout = tree("vertical", 0.4, below.split.after, leaf(shell))
assert(probe{ milo_operation = "capture" } == "mixed")

-- Adding a pane to it splits the pane beside it, as in a side rail. The shell's
-- 30 rows are 60% of the tab, so the rail has 20 of the tab's 50.
tiled.layout = below
actions.milo_usage(ctx)
made = splits[#splits]
assert(made.direction == "vertical" and made.anchor_id == history.block_id and made.layout.label == usage.label)
near((1 - made.ratio) * 0.3, 2 / 20)

-- Doctor counts Usage's expected rows in the rail's 20 of the tab's 50 rows,
-- where 40% of the rail caps a ten-row strip at eight.
tiled.layout = tree("vertical", 0.6, leaf(shell, {0, 0, 1, 0.6}),
  tree("vertical", 0.6, leaf(outline, {0, 0.6, 1, 0.24}), leaf(usage, {0, 0.84, 1, 0.16})))
tiled.blocks = { shell, outline, usage }
sizes[shell.block_id] = { owner = "client:phone", columns = 45, rows = 30 }
sizes[usage.block_id] = { owner = "client:phone", columns = 45, rows = 8 }
assert(probe({ milo_operation = "doctor", caller = shell.block_id }, "v1 b 0.4 0.7 10 ohu 101") == "ok b 0.4 8 8 ok none")

-- A trial beside an existing rail floats over the bottom edge.
assert(probe({ milo_operation = "trial" }, "v1 b 0.4 0.7 2 hou 110")
  == "ok window:work floating history=block:trial-history outline=block:trial-outline")
local bounds = floats[#floats].bounds
assert(bounds[1] == 0 and bounds[3] == 1)
near(bounds[2], 0.6)
near(bounds[4], 0.4)
profile_reply.stdout, sizes[usage.block_id] = "", nil
tiled.layout, tiled.blocks = leaf(shell), { shell }

-- Automatic sizing requires the owner's measurement and rechecks the shell
-- before splitting. A profile saved while the tab waits should still win.
local listener = assert(loadstring("local arrange_new_tabs = true\n" .. prefix .. code))("listener")
local split_count = #splits
local apply = listener.prepare_arrangement(ctx, "/my project")
assert(not apply(function() error("the tab was not measured yet") end))
sizes[shell.block_id] = { owner = "client:one", columns = 100, rows = 50 }
assert(not apply(function() error("claiming ownership is not a measurement") end))
sizes[shell.block_id].desired = {{ client_id = "client:one", rows = 50 }}
assert(not apply(function(owner) assert(owner == "client:one"); return true, true end) and #splits == split_count)
assert(apply(function() return false end) and #splits == split_count)

sizes[shell.block_id] = nil
apply = listener.prepare_arrangement(ctx, "/my project")
assert(not apply(function() error("the tab was not measured yet") end))
profile_reply.stdout = "v1 l 0.20 0.70 4 ohu 111"
sizes[shell.block_id] = { owner = "client:one", columns = 100, rows = 50,
  desired = {{ client_id = "client:one", rows = 50 }} }
assert(apply(function() return true end) and #splits == split_count + 1)
near(1 - splits[#splits].layout.ratio, 4 / 50)

-- An agent is recognised by its process name alone, also behind a path or under
-- a command it started. The project is the shell's directory, not an editor's.
local facts = listener.titles.facts
local zsh = { argv0 = "-zsh", name = "zsh", cwd = "/my project" }
local seen = facts{ foreground = { name = "2.1.0", argv0 = "claude", cwd = "/elsewhere" }, ancestors = { zsh } }
assert(seen.agent == "claude" and seen.cwd == "/my project")
assert(facts{ foreground = { name = "node", invoked_path = "/opt/bin/codex", cwd = "/work" } }.agent == "codex")
seen = facts{ foreground = { name = "git", argv0 = "git", cwd = "/work" },
  ancestors = { { name = "omp", argv0 = "/bin/omp" }, zsh } }
assert(seen.agent == "omp" and seen.cwd == "/my project")
seen = facts{ child = { name = "omp", argv0 = "omp", cwd = "/work" } }
assert(seen.agent == "omp" and seen.cwd == "/work")
seen = facts{ foreground = { name = "claude-notes", argv0 = "vim claude", cwd = "relative" } }
assert(not seen.agent and not seen.cwd and not next(facts(nil)))

-- Milo is asked with a directory and an agent's name. Anything but a title means it could not say.
title_reply.stdout = "=milo · claude\n"
assert(listener.titles.ask("/my project", "claude") == "milo · claude")
argv = commands[#commands]
assert(argv[2] == "tab-title" and argv[3] == "title" and argv[4] == "/my project" and argv[5] == "claude" and #argv == 5)
title_reply.stdout = "=\n"
assert(listener.titles.ask("/tmp") == "" and #commands[#commands] == 4)
title_reply.stdout = "milo\n"
assert(listener.titles.ask("/tmp") == nil)
title_reply.ok, title_reply.stdout = false, "=milo\n"
assert(not listener.titles.ask("/tmp") and not next(listener.titles.owned()))
title_reply.ok, title_reply.stdout = true, "window:0a-1\tmilo\nnoise\nwindow:0b-2\tmilo/rex · omp\n"
local owned = listener.titles.owned()
assert(owned["window:0a-1"] == "milo" and owned["window:0b-2"] == "milo/rex · omp" and not owned.noise)
listener.titles.forget{ "window:0a-1", "window:0b-2" }
argv = commands[#commands]
assert(argv[3] == "forget" and argv[4] == "window:0a-1" and argv[5] == "window:0b-2" and #argv == 5)

-- Milo names the files an answer depends on. While they read the same, the
-- directory is not asked about again, whichever tab it is in. Without such
-- files, as above, every question reaches Milo.
local asked = 0
for _, command in ipairs(commands) do
  if command[3] == "title" then asked = asked + 1 end
end
-- Whether Milo was started `times` times to answer since the last check.
local function started(times)
  local count = 0
  for _, command in ipairs(commands) do
    if command[3] == "title" then count = count + 1 end
  end
  count, asked = count - asked, count
  return count == times
end
local function write(path, text)
  local out = assert(io.open(path, "w"))
  out:write(text)
  out:close()
end
local ask, global, override = listener.titles.ask, os.tmpname(), os.tmpname()
local grounds = "\n" .. global .. "\n" .. override .. "\n"
write(global, "")
os.remove(override)
title_reply.stdout = "=" .. grounds
assert(ask("/off") == "" and ask("/off") == "" and ask("/off", "claude") == "" and started(1))

-- A choice saved for one worktree is noticed, in a file that was not there. With
-- titles on, the answer differs by agent, and each is asked for once.
write(override, "tab_titles = true\n")
title_reply.stdout = "=milo" .. grounds
assert(ask("/off") == "milo" and started(1))
title_reply.stdout = "=milo · omp" .. grounds
assert(ask("/off", "omp") == "milo · omp" and started(1))
assert(ask("/off") == "milo" and ask("/off", "omp") == "milo · omp" and started(0))

-- So is a change to the global choice, and the override being taken away.
write(global, "tab_titles = false\n")
title_reply.stdout = "=milo · codex" .. grounds
assert(ask("/off", "codex") == "milo · codex" and started(1))
os.remove(override)
title_reply.stdout = "=" .. grounds
assert(ask("/off", "codex") == "" and ask("/off") == "" and started(1))

-- An answer Milo could not give is not kept.
title_reply.ok = false
assert(ask("/failing") == nil and started(1))
title_reply.ok = true
assert(ask("/failing") == "" and ask("/failing") == "" and started(1))

-- Nor is one without grounds, as when Git could not run. It is passed on that
-- once and takes nothing from what is kept for the directory.
write(override, "tab_titles = true\n")
title_reply.stdout = "=milo · omp" .. grounds
assert(ask("/kept", "omp") == "milo · omp" and started(1))
title_reply.stdout = "=\n"
assert(ask("/uncached") == "" and started(1))
assert(ask("/kept") == "" and started(1))
assert(ask("/kept", "omp") == "milo · omp" and started(0))
title_reply.stdout = "=milo" .. grounds
assert(ask("/kept") == "milo" and started(1))

-- If the directory turns out to depend on other files, as inside a new
-- repository of its own, what was kept for the old ones goes.
title_reply.stdout = "=inner · codex\n" .. global .. "\n"
assert(ask("/kept", "codex") == "inner · codex" and started(1))
title_reply.stdout = "=inner · omp\n" .. global .. "\n"
assert(ask("/kept", "omp") == "inner · omp" and started(1))
assert(ask("/kept", "codex") == "inner · codex" and ask("/kept", "omp") == "inner · omp" and started(0))
os.remove(override)

-- Outside a project the answer stands until a repository appears, as a folder too.
title_reply.stdout = "=\n" .. override .. "/HEAD\n" .. override .. "\n"
assert(ask("/plain") == "" and ask("/plain", "omp") == "" and started(1))
assert(os.execute("mkdir '" .. override .. "'") == 0)
assert(ask("/plain") == "" and started(1))
assert(os.remove(override) and os.remove(global))

-- Nothing above named a session: not another action, nor the part of the listener kept in this file.
assert(#named == 0)

-- The explicit action names the session it was run in for its shell's project.
-- It makes no session, and asks no app to show one.
tiled.layout, tiled.blocks = leaf(shell), { shell }
title_reply.stdout = "milo/rex-titles\n"
rex.client = { queue = function() error("the action asked an app to do something") end }
local app = { session_id = "session:other", block_id = ctx.block_id, client_id = "client:app", origin = "palette" }
assert(actions.milo_name_session(app) == "Named this session milo/rex-titles.")
argv = commands[#commands]
assert(argv[2] == "tab-title" and argv[3] == "name" and argv[4] == "/my project" and #argv == 4)
assert(#named == 1 and named[1].session_id == "session:other" and named[1].label == "milo/rex-titles")
actions.milo_name_session(ctx)
assert(#named == 2 and named[2].session_id == ctx.session_id)

-- Outside a Git project the session keeps its name, and the action passes on Milo's reason.
title_reply.ok, title_reply.stderr = false, "This shell is not in a Git project.\n"
ok, why = pcall(actions.milo_name_session, ctx)
assert(not ok and why == "This shell is not in a Git project." and #named == 2)
title_reply.ok, title_reply.stdout, title_reply.stderr = true, "two\nnames\n", nil
ok, why = pcall(actions.milo_name_session, ctx)
assert(not ok and why == "Could not name this session." and #named == 2)

-- If Rex refuses the name, the action says so.
title_reply.stdout, rename_reply, rename_error = "milo\n", nil, "not_found"
ok, why = pcall(actions.milo_name_session, ctx)
assert(not ok and why == "not_found" and #named == 3)

-- Rex for Mac's quick terminal keeps its session's name, which shows nowhere in it.
session.label = "quick-terminal"
local asked_before = #commands
ok, why = pcall(actions.milo_name_session, ctx)
assert(not ok and why == "The quick terminal's session keeps its name, so Milo did not rename it.")
assert(#named == 3 and #commands == asked_before)
-- Only the quick terminal's own name counts: a session named like it is named as usual.
session.label, rename_reply, rename_error = "quick-terminal notes", { revision = 3 }, nil
assert(actions.milo_name_session(ctx) == "Named this session milo.")
assert(#named == 4 and named[4].label == "milo" and #commands == asked_before + 1)
session.label = nil

-- A new agent task asks for what is missing and hands every answer to one
-- `milo task new`, each as an argument of its own. It creates no session itself.
local function hex(text)
  return (text:gsub(".", function(c) return string.format("%02x", c:byte()) end))
end
local two_agents = "project " .. hex("/my project") .. "\nagent claude Claude Code\nagent opencode OpenCode\n"
  .. "worktree " .. hex("/my project") .. " " .. hex("main") .. " here\n"
  .. "worktree " .. hex("/my project-worktrees/fix it") .. " " .. hex("fix/it") .. " -\n"
  .. "worktree " .. hex("/elsewhere") .. " - -\n"
  .. "branch " .. hex("parked") .. "\nbase " .. hex("main") .. "\nbase " .. hex("origin/main") .. "\n"
local started_reply = { ok = true, stdout = "worktree /my project-worktrees/feature-x\n"
  .. "session session:01a212ce-82f4-7ed0-bdb4-88aa2edd12fa\n" }
local function task_commands()
  local found = {}
  for _, command in ipairs(commands) do
    if command[2] == "task" then found[#found + 1] = command end
  end
  return found
end
local function words(command)
  return table.concat(command, "\0", 2)
end
local literal = '--print $(touch /tmp/x); `id` "q"'
local questions = {}
local function answers(picks, inputs)
  questions = {}
  pick_answer = function(prompt)
    questions[#questions + 1] = prompt
    local answer = table.remove(picks, 1)
    if answer == nil then return nil, "cancelled" end
    return answer
  end
  input_answer = function(prompt)
    questions[#questions + 1] = prompt
    local answer = table.remove(inputs, 1)
    if answer == nil then return nil, "cancelled" end
    return answer
  end
end
options_reply, task_reply = { ok = true, stdout = two_agents }, started_reply
answers({ "claude", "new", { text = " origin/main " } }, { " feature/x ", literal })
local result = actions.milo_new_agent_task(ctx, {})
assert(result.worktree == "/my project-worktrees/feature-x")
assert(result.session_id == "session:01a212ce-82f4-7ed0-bdb4-88aa2edd12fa")
assert(#task_commands() == 1)
assert(words(task_commands()[1]) == table.concat({ "task", "new", "--project", "/my project", "--agent", "claude",
  "--branch", "feature/x", "--base", "origin/main", "--prompt", literal }, "\0"))
assert(#questions == 5 and #questions[1].items == 2 and questions[1].items[2].title == "OpenCode")
-- The worktree question lists a new worktree first, then each worktree with its branch and folder.
local places = questions[2].items
assert(#places == 4 and places[1].id == "new" and places[2].title == "main" and places[2].detail == "this checkout")
assert(places[3].title == "fix/it" and places[3].subtitle == "/my project-worktrees/fix it")
assert(places[4].title == "No branch" and places[4].subtitle == "/elsewhere")
assert(questions[4].allow_other and questions[4].items[1].id == "main" and questions[4].items[2].id == "origin/main")
assert(questions[5].title == "Task for Claude Code")

-- With one agent installed nobody is asked which. An existing worktree takes
-- no branch, and an empty task starts the agent with no prompt.
options_reply = { ok = true, stdout = two_agents:gsub("agent opencode OpenCode\n", "") }
answers({ "2" }, { "" })
actions.milo_new_agent_task(ctx, {})
assert(#questions == 2 and questions[1].title == "Where the agent works")
assert(words(task_commands()[2]) == table.concat({ "task", "new", "--project", "/my project", "--agent", "claude",
  "--worktree", "/my project-worktrees/fix it" }, "\0"))

-- A branch that exists without a worktree is used as it is: no commit is asked for.
answers({ "new" }, { "parked", "go" })
actions.milo_new_agent_task(ctx, {})
assert(#questions == 3)
assert(words(task_commands()[3]):match("%-%-agent%z" .. "claude%z%-%-branch%zparked%z%-%-prompt%zgo$"))

-- Closing any question starts nothing: no worktree and no session can exist.
options_reply = { ok = true, stdout = two_agents }
for _, given in ipairs{ { {}, {} }, { { "opencode" }, {} }, { { "opencode", "new" }, {} },
  { { "opencode", "new" }, { "feature/y" } }, { { "opencode", "new", "main" }, { "feature/y" } },
  { { "opencode", "1" }, {} } } do
  answers(given[1], given[2])
  assert(actions.milo_new_agent_task(ctx, {}) == nil and #task_commands() == 3)
end

-- Every choice passed as an argument asks nothing, as from `rex do` or a key binding.
pick_answer, input_answer = nil, nil
actions.milo_new_agent_task(ctx, { agent = "opencode", worktree = "/elsewhere", prompt = "tidy up" })
assert(words(task_commands()[4]) == table.concat({ "task", "new", "--project", "/my project", "--agent", "opencode",
  "--worktree", "/elsewhere", "--prompt", "tidy up" }, "\0"))

-- No agent installed, no app to ask, and Milo's own refusals all end the action with a reason.
options_reply = { ok = true, stdout = "project " .. hex("/my project") .. "\n" }
ok, why = pcall(actions.milo_new_agent_task, ctx, {})
assert(not ok and why:match("Claude Code, Codex, oh%-my%-pi and OpenCode") and #task_commands() == 4)
options_reply = { ok = false, stdout = "", stderr = "This shell is not in a Git project.\n" }
ok, why = pcall(actions.milo_new_agent_task, ctx, {})
assert(not ok and why == "This shell is not in a Git project." and #task_commands() == 4)
options_reply = { ok = true, stdout = two_agents }
-- Each of the five questions, a list or a line of text, says why it got no answer and starts nothing.
for _, given in ipairs{ { {}, {} }, { { "opencode" }, {} }, { { "opencode", "new" }, {} },
  { { "opencode", "new" }, { "feature/y" } }, { { "opencode", "new", "main" }, { "feature/y" } } } do
  unanswered(function(reason, detail)
    local picks, inputs = { unpack(given[1]) }, { unpack(given[2]) }
    pick_answer = function()
      if #picks == 0 then return nil, reason, detail end
      return table.remove(picks, 1)
    end
    input_answer = function()
      if #inputs == 0 then return nil, reason, detail end
      return table.remove(inputs, 1)
    end
    local done, result = pcall(actions.milo_new_agent_task, ctx, {})
    assert(#task_commands() == 4)
    return done, result
  end, "Answer in a connected Rex app, or pass every choice as an argument.")
end
task_reply = { ok = false, stdout = "", stderr = "milo: Codex (codex) is not installed on this computer; nothing was created\n" }
ok, why = pcall(actions.milo_new_agent_task, ctx, { agent = "codex", branch = "b", base = "main", prompt = "" })
assert(not ok and why == "Codex (codex) is not installed on this computer; nothing was created")
assert(#task_commands() == 5 and not words(task_commands()[5]):match("%-%-prompt"))
task_reply = { ok = false, timed_out = true, stdout = "", stderr = "" }
ok, why = pcall(actions.milo_new_agent_task, ctx, { agent = "claude", worktree = "/elsewhere", prompt = "x" })
assert(not ok and why:match("did not finish in time"))
pick_answer, input_answer = nil, nil

local function mac_shell(pid, login)
  local wrapper = { pid = login, name = "login", path = "/usr/bin/login", user_id = 0 }
  return { child = wrapper, ancestors = { wrapper },
    foreground = { pid = pid, user_id = 501, name = "zsh", argv0 = "-zsh", path = "/bin/zsh", cwd = "/my project" } }
end
local linux_shell = { pid = 33, user_id = 501, name = "bash", argv0 = "-bash",
  path = "/usr/bin/bash", cwd = "/my project" }
local function restore_rail()
  tiled.layout, tiled.blocks = saved_rail, { shell, editor, usage, history, outline }
  processes[outline.block_id] = mac_shell(11, 10)
  processes[history.block_id] = mac_shell(21, 20)
  processes[usage.block_id] = { foreground = linux_shell, child = linux_shell }
  ps_reply = { ok = true, stdout = "10 1 ttys000\n11 10 ttys000\n20 1 ttys001\n21 20 ttys001\n33 1 pts/2\n" }
end

restore_rail()
local close_count, add_count = #closed, #splits
assert(observe() == "restored") -- Doctor is read-only and does not compare shell sizes.
local memory = assert(loadstring(prefix .. code))("listener")
local function resize_dirs()
  return memory.directories(ctx.session_id, assert(memory.snapshot(window)).rail)
end
assert(not resize_dirs())
local function aborted(message, action)
  local done, err = pcall(actions[action or "milo_layout"], ctx)
  assert(not done and err:find(message, 1, true), tostring(err))
  assert(#closed == close_count and #splits == add_count)
end
local picked = 0
local function inspect_prompt(prompt)
  picked = picked + 1
  assert(prompt.title == "Rebuild Milo sidebar?")
  assert(prompt.items[1].id == "keep" and prompt.items[2].id == "rebuild")
  assert(prompt.items[2].subtitle:find("Closes 3 restored shells", 1, true))
  assert(prompt.items[2].subtitle:find("discards their input and scrollback", 1, true))
end
pick_answer = function(prompt) inspect_prompt(prompt); return nil, "cancelled" end
actions.milo_layout(ctx)
pick_answer = function(prompt) inspect_prompt(prompt); return "keep" end
actions.milo_layout(ctx)
unanswered(function(reason, detail)
  pick_answer = function(prompt) inspect_prompt(prompt); return nil, reason, detail end
  local done, result = pcall(actions.milo_layout, ctx)
  assert(#closed == close_count and #splits == add_count)
  return done, result
end, "Run Milo: Arrange This Tab in a connected Rex app to confirm the rebuild.")
local asked = picked
aborted("Run Milo: Arrange This Tab to rebuild", "milo_outline")
aborted("Run Milo: Arrange This Tab to rebuild", "milo_choose_panes")
assert(picked == asked)

-- In a session on another host, the restored shells are checked with that host's ps.
do
  local back, ran = on_studio(), #there
  pick_answer = function(prompt) inspect_prompt(prompt); return "keep" end
  actions.milo_layout(remote)
  local ps = there[#there]
  assert(#there == ran + 3 and there[ran + 2].argv[5] == "read" and ps.argv[1] == "/bin/ps" and ps.argv[2] == "-A" and ps.options.env.LC_ALL == "C")
  -- Output that host's ps did not give is not read as a quiet shell.
  local idle = ps_reply
  ps_reply = { stdout = "10 1 ttys000\n11 10 ttys000\nps: unknown option\n" }
  local done, err = pcall(actions.milo_layout, remote)
  assert(not done and err:find("could not verify that the restored shells are idle", 1, true), tostring(err))
  ps_reply = idle
  assert(#closed == close_count and #splits == add_count)
  back()
  picked = asked
end

-- A busy, nested, unreadable, or mixed rail does not ask to close anything.
local idle_outline = processes[outline.block_id]
local function unsupported(process)
  processes[outline.block_id] = process
  assert(observe() == "unverified")
  aborted("could not verify what is running")
  aborted("could not verify what is running", "milo_choose_panes")
  assert(picked == asked)
end
unsupported(nil)
unsupported(running)
unsupported{ child = idle_outline.child, ancestors = { idle_outline.foreground, idle_outline.child },
  foreground = { pid = 12, name = "sleep", path = "/bin/sleep", argv0 = "sleep", cwd = "/my project", user_id = 501 } }
unsupported{ child = idle_outline.child, ancestors = { idle_outline.foreground, idle_outline.child },
  foreground = { pid = 12, name = "zsh", path = "/bin/zsh", argv0 = "-zsh", cwd = "/my project", user_id = 501 } }
processes[outline.block_id] = idle_outline
outline.flavor = terminal .. ".other"
aborted("could not verify what is running")
outline.flavor = terminal .. ".shell"
outline.host_id = "host:remote"
aborted("could not verify that the restored shells are idle")
outline.host_id = "host:local"

-- Rex can run a pane's saved command again, under the shells it starts it
-- through. Milo's own binary there, with this pane's role, counts as running;
-- anything that does not match exactly stays unverified and nothing is closed.
local milo_bin = "/test/bin/milo"
local saved_processes = { processes[outline.block_id], processes[history.block_id], processes[usage.block_id] }
local function resumed(role, pid, wrappers, shell)
  local login = { pid = pid, name = "login", path = "/usr/bin/login", user_id = 0 }
  local front = { pid = pid + 3, user_id = 501, name = "milo", argv0 = milo_bin, path = milo_bin, invoked_path = milo_bin, cwd = "/my project" }
  args_reply[tostring(front.pid)] = { ok = true, stdout = milo_bin .. " " .. role .. (shell and " --shell " .. shell or "") .. "\n" }
  local chain = {}
  for i = 1, wrappers do chain[i] = { pid = pid + i, name = "bash", argv0 = "sh", path = "/bin/bash", user_id = 501 } end
  chain[#chain + 1] = login
  return { child = login, ancestors = chain, foreground = front }
end
local function resume_all()
  processes[outline.block_id] = resumed("outline", 100, 2, "block:0001-ab")
  processes[history.block_id] = resumed("history", 200, 2)
  processes[usage.block_id] = resumed("usage", 300, 2, "block:0001-ab")
end
resume_all()
assert(observe():match("^ok "))
for _, block in ipairs{ outline, history, usage } do processes[block.block_id].child.cwd = "/wrapper" end
assert(table.concat(assert(resize_dirs()), ",") == "/my project")
processes[usage.block_id].foreground.cwd = "/another worktree"
assert(table.concat(assert(resize_dirs()), ",") == "/another worktree,/my project")
processes[usage.block_id].foreground.cwd = "relative"
assert(not resize_dirs())
resume_all()
local linux = resumed("outline", 400, 2, "block:0001-ab")
linux.child = linux.ancestors[2]
linux.ancestors[3] = nil
processes[outline.block_id] = linux
assert(observe():match("^ok "))
processes[outline.block_id] = saved_processes[1]
assert(observe() == "unverified") -- One resumed pane beside restored shells is mixed.
assert(not resize_dirs())
resume_all()
local function refused(change)
  resume_all()
  change()
  assert(observe() == "unverified")
  assert(not resize_dirs())
  resume_all()
end
refused(function() args_reply["103"] = { ok = true, stdout = milo_bin .. " history --shell block:0001-ab\n" } end)
refused(function() args_reply["103"] = { ok = true, stdout = milo_bin .. " outline --shell block:0001-ab --peek-origin x\n" } end)
refused(function() args_reply["103"] = { ok = true, stdout = milo_bin .. " outline --shell /bin/zsh\n" } end)
refused(function() args_reply["103"] = { ok = true, stdout = "/other/milo outline\n" } end)
refused(function() args_reply["103"] = { ok = false, stdout = "" } end)
refused(function() args_reply["103"] = nil end)
refused(function() processes[outline.block_id].foreground.path = "/other/milo" end)
refused(function() processes[outline.block_id].foreground.argv0 = "milo" end)
refused(function() processes[outline.block_id].foreground.user_id = 0 end)
refused(function() processes[outline.block_id].ancestors[1].name = "sudo" end)
refused(function() processes[outline.block_id].ancestors[1].user_id = 0 end)
refused(function() processes[outline.block_id].ancestors[3].user_id = 501 end)
refused(function() processes[outline.block_id].ancestors[3] = { pid = 999, name = "login", path = "/usr/bin/login", user_id = 0 } end)
refused(function() processes[outline.block_id].ancestors = {} end)
refused(function() outline.host_id = "host:remote" end)
outline.host_id = "host:local"
refused(function() uid_reply = { ok = true, stdout = "0\n" } end)
uid_reply = { ok = true, stdout = "501\n" }
refused(function() uid_reply = { ok = false, stdout = "" } end)
uid_reply = { ok = true, stdout = "501\n" }
refused(function() uid_reply = { ok = true, stdout = "501 502\n" } end)
uid_reply = { ok = true, stdout = "501\n" }
refused(function() processes[outline.block_id].foreground.invoked_path = "/other/milo" end)
refused(function() processes[outline.block_id].foreground.pid = processes[outline.block_id].child.pid end)
refused(function()
  local chain = processes[outline.block_id].ancestors
  for i = 1, 4 do table.insert(chain, 1, { pid = 900 + i, name = "bash", user_id = 501 }) end
end)
refused(function() processes[outline.block_id].ancestors[1].name = "milo" end)
resume_all()

-- Homebrew's launcher is a link: Rex reports the installed file as the path and
-- keeps the launcher as the invoked path and argv0. That file counts only while
-- the saved launcher points to it now.
local cellar = "/test/Cellar/milo/2/bin/milo"
link_reply = { ok = true, stdout = cellar .. "\n" }
local function resume_linked(path)
  resume_all()
  for _, block in ipairs{ outline, history, usage } do processes[block.block_id].foreground.path = path or cellar end
end
resume_linked()
assert(observe():match("^ok "))
processes[usage.block_id].foreground.cwd = "/another worktree"
assert(table.concat(assert(resize_dirs()), ",") == "/another worktree,/my project")
local function link_refused(change)
  resume_linked()
  change()
  assert(observe() == "unverified")
  assert(not resize_dirs())
  link_reply, file_reply = { ok = true, stdout = cellar .. "\n" }, { ok = true, stdout = "" }
end
link_refused(function() link_reply = { ok = false, stdout = "" } end)
link_refused(function() link_reply = { ok = true, stdout = "" } end)
link_refused(function() link_reply = { ok = true, stdout = "relative/milo\n" } end)
link_refused(function() link_reply = { ok = true, stdout = cellar .. "\n/other\n" } end)
link_refused(function() link_reply = { ok = true, stdout = "/test/Cellar/milo/3/bin/milo\n" } end)
link_refused(function() file_reply = { ok = false, stdout = "" } end)
link_refused(function() for _, block in ipairs{ outline, history, usage } do processes[block.block_id].foreground.path = "/test/Cellar/milo/1/bin/milo" end end)
link_refused(function() processes[history.block_id].foreground.path = "/test/Cellar/milo/1/bin/milo" end)
link_refused(function() processes[outline.block_id].foreground.path = "/elsewhere/milo" end)
link_refused(function() processes[outline.block_id].foreground.invoked_path = "/test/opt/milo/bin/milo" end)
link_refused(function() processes[outline.block_id].foreground.invoked_path = "milo" end)
link_refused(function() processes[outline.block_id].foreground.argv0 = "milo" end)
link_refused(function() processes[outline.block_id].foreground.path = nil end)
link_refused(function()
  for _, block in ipairs{ outline, history, usage } do processes[block.block_id].foreground.path = nil end
  link_reply = { ok = false, stdout = "" }
end)
link_refused(function()
  for _, block in ipairs{ outline, history, usage } do processes[block.block_id].foreground.path = nil end
  file_reply = { ok = false, stdout = "" }
end)
link_reply = { ok = false, stdout = "" }
resume_all()
for i, original in ipairs{ outline, history, usage } do processes[original.block_id] = saved_processes[i] end
args_reply = {}

for _, block in ipairs{ outline, history, usage } do
  processes[block.block_id] = { child = { path = milo_bin, cwd = "/launch" }, foreground = { cwd = "/other" } }
end
assert(table.concat(assert(resize_dirs()), ",") == "/launch")
outline.host_id = "host:remote"
assert(not resize_dirs())
outline.host_id = "host:local"
processes[outline.block_id].last_exit = {}
assert(not resize_dirs())
processes[outline.block_id] = { child = { argv0 = milo_bin, path = "/bin/bash", cwd = "/launch" } }
assert(not resize_dirs())
restore_rail()

-- Rex still reports the shell in the foreground with a background job.
local quiet_ps = ps_reply.stdout
ps_reply.stdout = quiet_ps .. "22 21 ??\n"
aborted("could not verify that the restored shells are idle")
ps_reply.stdout = quiet_ps .. "22 1 ttys001\n"
aborted("could not verify that the restored shells are idle")
ps_reply.stdout = quiet_ps
assert(picked == asked)

-- Recheck the identity, membership, and any newly started jobs after the picker yields.
pick_answer = function() processes[outline.block_id] = mac_shell(51, 50); return "rebuild" end
aborted("a restored shell changed")
processes[outline.block_id] = idle_outline
pick_answer = function() outline.label = "user shell"; return "rebuild" end
aborted("a restored shell changed")
outline.label = "milo:outline"
pick_answer = function() ps_reply.stdout = quiet_ps .. "22 21 ttys001\n"; return "rebuild" end
aborted("could not verify that the restored shells are idle")
ps_reply.stdout = quiet_ps

local app_answers
on_close = function(id)
  tiled.layout = remove(tiled.layout, id)
  for i, block in ipairs(tiled.blocks) do
    if block.block_id == id then table.remove(tiled.blocks, i); break end
  end
  session.revision, app_answers = session.revision + 1, true
end

-- A pane that changes while a shell is being checked stops the rebuild before anything is closed.
local confirmed
pick_answer = function() confirmed = true; return "rebuild" end
on_ps = function()
  if confirmed then outline.label, session.revision = "user shell", session.revision + 1 end
end
aborted("a restored shell changed")
outline.label, confirmed = "milo:outline", false

-- A Rex app answers each close a moment later, while the next shell is being
-- checked: it moves the focus, and the session's revision rises with no pane
-- changed. One confirmation must still rebuild the whole sidebar.
on_ps = function()
  if app_answers then
    app_answers, session.revision, window.focused_block_id = false, session.revision + 1, editor.block_id
  end
end

-- Confirmation replaces only those three shells and rebuilds against the
-- preserved work area, even if the action was run from a shell being closed.
pick_answer = function(prompt)
  inspect_prompt(prompt)
  profile_reply.stdout = "v1 r 0.32 0.7 2 uho 111 438000 292000 270000"
  return "rebuild"
end
-- The shells were the user's, so on a server that can hold them, each close
-- can be taken back with Undo Close by the app that ran the action.
help_reply = preview_help
actions.milo_layout{ session_id = ctx.session_id, block_id = usage.block_id }
assert(#closed == close_count + 3 and #splits == add_count + 1)
assert(closed[close_count + 1] == usage.block_id and closed[close_count + 2] == history.block_id
  and closed[close_count + 3] == outline.block_id)
assert(held[close_count + 1] == 60 and held[close_count + 2] == 60 and held[close_count + 3] == 60)
assert(#tiled.blocks == 2 and tiled.blocks[1] == shell and tiled.blocks[2] == editor)
on_ps, window.focused_block_id = nil, shell.block_id
made = splits[#splits]
assert(made.anchor_id == work.split.split_id and made.side == "after")
near(1 - made.ratio, .32)
near(1 - made.layout.ratio, .438)
near(made.layout.before.ratio * made.layout.ratio, .27)
assert(made.layout.before.before.label == usage.label and made.layout.before.after.label == history.label
  and made.layout.after.label == outline.label)

-- Close Panes in This Tab is a person's own close, so it can be undone too,
-- but only on a server whose block.close takes undoable_for_secs. Every other
-- server closes at once, as before, and an answer that can't be read is asked
-- for again next time rather than remembered.
local function close_panes(help)
  rex.args, help_reply = nil, help
  tiled.layout, tiled.blocks = saved_rail, { shell, editor }
  for _, role in ipairs{ "usage", "history", "outline" } do
    tiled.blocks[#tiled.blocks + 1] = { block_id = "block:" .. role, label = "milo:" .. role, creator_name = terminal }
  end
  local before = #closed
  actions.milo_close(ctx)
  assert(#closed == before + 3)
  local kept = {}
  for i = before + 1, #closed do kept[#kept + 1] = held[i] end
  assert(kept[1] == kept[2] and kept[2] == kept[3])
  return kept[1]
end
local function fresh(help)
  rex.args = nil
  assert(loadstring(prefix .. code))()
  return close_panes(help)
end
-- The rebuild's stand-in edits the very list a view hands out; a real view is a copy.
local rebuild_close, layout_before, blocks_before = on_close, tiled.layout, tiled.blocks
on_close = nil
for _, server in ipairs{ { older_help, false }, { stable_help, false }, { preview_help, 60 } } do
  help_calls = 0
  assert(fresh(server[1]) == server[2])
  assert(close_panes(server[1]) == server[2] and help_calls == 1) -- The server's answer is kept.
end
help_calls = 0
assert(fresh(nil) == false and fresh({}) == false and help_calls == 2)
assert(close_panes(preview_help) == 60 and close_panes(nil) == 60 and help_calls == 3)
tiled.layout, tiled.blocks, help_reply, on_close = layout_before, blocks_before, nil, rebuild_close

-- Open File from Terminal Output reads the pane it was run in, once, and only then.
assert(#output.reads == 0 and #output.runs == 0)
tiled.layout, tiled.blocks = tree("vertical", 0.6, leaf(shell), leaf(editor)), { shell, editor }
window.layers, window.focused_block_id = { tiled }, shell.block_id
shell.host_id = "host:local"
local build = { foreground = { name = "cargo", cwd = "/my project/crate", user_id = 501 },
  ancestors = { { name = "zsh", argv0 = "-zsh", cwd = "/my project" } },
  child = { name = "login", path = "/usr/bin/login", user_id = 0 } }
processes[shell.block_id] = build
local screen = "error[E0308]: mismatched types\n  --> src/disk.rs:184:17\n"
output.format = function(args)
  assert(args.format == "text" and args.unwrap and args.max_bytes == 262144)
  return { content = screen, eof = true, total = #screen }
end
local function reply(text) return { ok = true, stdout = text } end
local function opening(count)
  assert(#floats == count, #floats .. " readers opened")
  return floats[count] and floats[count].layout
end
local opened_before, closed_before, focus_before = #floats, #closed, #focus
local function unchanged()
  assert(#floats == opened_before and #closed == closed_before and #focus == focus_before)
end

-- One place opens at once, in a floating reader over the source's tab, at its line.
output.listed = reply("found 1 outside 0\nsrc/disk.rs:184:17\terror[E0308]: mismatched types\n")
output.opened = reply("view\t/my project\t/my project/src/disk.rs\t184:17\tdisk.rs\n")
pick_answer = nil
actions.milo_open_output(ctx, {})
assert(#output.reads == 1 and output.reads[1].name == "format" and output.reads[1].block == shell.block_id)
local list, open = output.runs[1].argv, output.runs[2].argv
assert(list[3] == "list" and list[4] == "/my project/crate" and #list == 4 and output.runs[1].stdin == screen)
assert(open[3] == "open" and open[4] == "/my project/crate" and open[5] == "src/disk.rs:184:17" and #open == 5)
local reader_pane = opening(opened_before + 1)
local view = reader_pane.options.command
assert(view[1] == "/usr/bin/env" and view[2] == "MILO_PREVIEW_SOURCE=session:1 window:work shell block:shell")
assert(view[3] == "/test/bin/milo" and view[4] == "view" and view[5] == "/my project/src/disk.rs")
assert(view[6] == "--line" and view[7] == "184:17" and #view == 7)
assert(reader_pane.label == "disk.rs" and reader_pane.options.cwd == "/my project" and reader_pane.options.shell == "none")
assert(floats[#floats].window_id == window.window_id and floats[#floats].focus)
opened_before = #floats

-- Several places ask in the palette, most recent first, each with what was said about it.
-- Moving the focus while the palette is open changes neither the pane read nor the tab used.
output.listed = reply("found 2 outside 1\ndocs/migration.md\tI updated docs/migration.md.\nsrc/disk.rs:184:17\t\n")
output.opened = reply("view\t/my project\t/my project/docs/migration.md\t-\tmigration.md\n")
local asked
pick_answer = function(prompt)
  asked = prompt
  window.focused_block_id, session.active_window_id = editor.block_id, "window:elsewhere"
  processes[shell.block_id] = { foreground = { name = "zsh", cwd = "/elsewhere" } }
  return "docs/migration.md"
end
actions.milo_open_output(ctx, {})
assert(asked.title == "Open file from terminal output" and #asked.items == 2)
assert(asked.items[1].id == "docs/migration.md" and asked.items[1].subtitle == "I updated docs/migration.md.")
assert(asked.items[2].title == "src/disk.rs:184:17" and asked.items[2].subtitle == nil)
open = output.runs[#output.runs].argv
assert(open[4] == "/my project/crate" and open[5] == "docs/migration.md" and #output.reads == 2)
view = opening(opened_before + 1).options.command
assert(view[5] == "/my project/docs/migration.md" and #view == 5 and floats[#floats].window_id == window.window_id)
window.focused_block_id, session.active_window_id, processes[shell.block_id] = shell.block_id, window.window_id, build
opened_before = #floats

-- A list that gets no answer opens nothing and says why; a choice can be passed instead.
unanswered(function(reason, detail)
  pick_answer = no_pick(reason, detail)
  local done, result = pcall(actions.milo_open_output, ctx, {})
  assert(#floats == opened_before)
  return done, result
end, "Choose a file in a connected Rex app, or pass choice.")
pick_answer = nil
ok, why = pcall(actions.milo_open_output, ctx, { choice = "/etc/passwd" })
assert(not ok and why == "That file is not in this pane's recent output.")
unchanged()
actions.milo_open_output(ctx, { choice = "src/disk.rs:184:17" })
assert(output.runs[#output.runs].argv[5] == "src/disk.rs:184:17")
opening(opened_before + 1)
opened_before = #floats

-- Every floating terminal of the tab that is not a Milo rail or peek is offered to Milo, which
-- asks the readers among them; the one that took the file is brought forward.
-- Nothing is closed for it: a reader with a draft keeps it.
local reader = { block_id = "block:reader", label = "notes.md", creator_name = terminal }
local scratch = { block_id = "block:scratch", creator_name = terminal }
local peek_pane = { block_id = "block:peek", label = "milo:peek:outline", creator_name = terminal }
local browser = { block_id = "block:browser", creator_name = "browser" }
window.layers[2] = { kind = "floating", layer_id = "layer:reader", blocks = { reader, peek_pane } }
window.layers[3] = { kind = "floating", layer_id = "layer:other", blocks = { browser, scratch } }
output.listed = reply("found 1 outside 0\nsrc/disk.rs:9\tsrc/disk.rs:9: warning: unused\n")
output.opened = reply("shown\tblock:reader\tdisk.rs\n")
actions.milo_open_output(ctx, {})
open = output.runs[#output.runs].argv
assert(#open == 7 and open[6] == reader.block_id and open[7] == scratch.block_id)
assert(#floats == opened_before and #closed == closed_before)
assert(#focus == focus_before + 1 and focus[#focus] == reader.block_id)
assert(relabeled[#relabeled].block_id == reader.block_id and relabeled[#relabeled].label == "disk.rs")
focus_before = #focus
-- An answer naming a pane that was not offered opens nothing.
output.opened = reply("shown\tblock:peek\tdisk.rs\n")
ok, why = pcall(actions.milo_open_output, ctx, {})
assert(not ok and why == "Rex could not open the reader.")
unchanged()
window.layers[2], window.layers[3] = nil, nil

-- No file of the worktree says so, with Milo's reason where it gave one, and opens nothing.
local function refused(message, args)
  local runs = #output.runs
  local done, err = pcall(actions.milo_open_output, ctx, args or {})
  assert(not done and err == message, tostring(err))
  unchanged()
  return #output.runs - runs
end
output.listed = reply("found 0 outside 0\n")
assert(refused("No project files found in this pane's recent output.") == 1)
output.listed = reply("found 0 outside 2\n")
assert(refused("This pane's recent output names only files outside its worktree, so Milo opened nothing.") == 1)
output.listed = { ok = false, stdout = "", stderr = "Milo could not find the folder this pane is working in.\n" }
assert(refused("Milo could not find the folder this pane is working in.") == 1)
output.listed = reply("found 1 outside 0\nsrc/disk.rs\t\n")
output.opened = { ok = false, stdout = "", stderr = "That is not a file of this pane's worktree.\n" }
assert(refused("That is not a file of this pane's worktree.") == 2)

-- A pane whose files Milo cannot place is not read at all.
local reads = #output.reads
local function unread(message)
  assert(refused(message) == 0 and #output.reads == reads)
end
ctx.block_id = editor.block_id
unread("Focus the terminal whose output names the file, then try again.")
ctx.block_id = outline.block_id
table.insert(tiled.blocks, outline)
unread("This is a Milo pane. Focus the terminal whose output names the file, then try again.")
table.remove(tiled.blocks)
ctx.block_id = shell.block_id
shell.host_id = "host:remote"
unread("This pane's output may name files on another computer, so Milo opened nothing.")
shell.host_id = "host:local"
processes[shell.block_id] = { foreground = { name = "ssh", cwd = "/my project" }, ancestors = build.ancestors }
unread("This pane's output may name files on another computer, so Milo opened nothing.")
processes[shell.block_id] = { foreground = { name = "vim", cwd = "/my project" },
  ancestors = { { name = "zsh", cwd = "/home/me" }, { name = "mosh-client" } } }
unread("This pane's output may name files on another computer, so Milo opened nothing.")
processes[shell.block_id] = { foreground = { name = "sudo", user_id = 0 } }
unread("Milo could not tell which folder this pane is working in, so it opened nothing.")
processes[shell.block_id] = false
unread("Milo could not tell which folder this pane is working in, so it opened nothing.")
processes[shell.block_id] = build

-- Long output is read from its end, in the parts Rex returns, and never past the limit.
local long = string.rep("old line\n", 40000) .. "src/disk.rs:3: recent\n"
output.format = function() return { content = long:sub(1, 100), id = 7, total = #long } end
output.blob_read = function(args)
  assert(args.id == 7 and args.offset >= #long - 262144)
  local data = long:sub(args.offset + 1, args.offset + 100000)
  return { data = data, eof = args.offset + #data == #long }
end
output.listed = reply("found 1 outside 0\nsrc/disk.rs:3\tsrc/disk.rs:3: recent\n")
output.opened = reply("view\t/my project\t/my project/src/disk.rs\t3\tdisk.rs\n")
actions.milo_open_output(ctx, {})
local sent = output.runs[#output.runs - 1].stdin
assert(#sent < 262144 and #sent > 262144 - 10 and sent:sub(1, 9) == "old line\n" and sent:sub(-22) == "src/disk.rs:3: recent\n")
assert(#output.reads == reads + 4 and output.reads[reads + 2].args.offset == #long - 262144)
opening(opened_before + 1)
opened_before, reads = #floats, #output.reads

-- In a session on another host, that host's Milo is given the end of the
-- output, which must fit in an environment variable, and opens the reader.
do
  local back = on_studio()
  local given
  studio.helpers["output-files"] = function(argv, options)
    if argv[5] == "list" then
      assert(argv[6] == "/my project/crate" and #argv == 6)
      given = options.env.MILO_HOST_INPUT
      return "found 1 outside 0\nsrc/disk.rs:3\tsrc/disk.rs:3: recent\n"
    end
    assert(argv[5] == "open" and argv[6] == "/my project/crate" and argv[7] == "src/disk.rs:3")
    return "view\t/my project\t/my project/src/disk.rs\t3\tdisk.rs\n"
  end
  long = string.rep("old line\n", 40000) .. "src/disk.rs:3: re\0cent\n"
  -- A long line without a tab among the files listed there is passed over, quickly.
  local list = studio.helpers["output-files"]
  studio.helpers["output-files"] = function(argv, options)
    local out = list(argv, options)
    if argv[5] == "list" then out = out:gsub("\n", "\n" .. string.rep("y", 200000) .. "\n", 1) end
    return out
  end
  local began = os.clock()
  local done, err = pcall(actions.milo_open_output, remote, { choice = string.rep("y", 200000) })
  assert(not done and err == "That file is not in this pane's recent output.", tostring(err))
  assert(os.clock() - began < 2, "reading a long line took " .. (os.clock() - began) .. " seconds")
  studio.helpers["output-files"] = list
  actions.milo_open_output(remote, {})
  assert(#given <= 96 * 1024 and #given > 96 * 1024 - 10)
  assert(given:sub(1, 9) == "old line\n" and given:sub(-22) == "src/disk.rs:3: recent\n" and not given:find("%z"))
  local command = opening(opened_before + 1).options.command
  assert(command[1] == "/usr/bin/env" and command[3] == studio_milo and command[4] == "view")
  opened_before, reads = #floats, #output.reads
  back()
end
-- A read that stops short of the end would hide what was printed last.
output.blob_read = function() return { data = "", eof = false } end
assert(refused("Milo could not read this pane's recent output.") == 0)
output.format = function() end
assert(refused("Milo could not read this pane's recent output.") == 0)
assert(#closed == closed_before)

do
  local open_worktree = actions.milo_open_worktree
  local path = "/checkout with 雪"
  local hex = (path:gsub(".", function(c) return ("%02x"):format(c:byte()) end))
  local current = { argv0 = "-zsh", name = "zsh", path = "/bin/zsh", pid = 42, user_id = 501, cwd = "/my project" }
  local route = { child = current, foreground = current, ancestors = {} }
  processes[shell.block_id] = route
  shell.host_id, shell.flavor = "host:local", terminal .. ".shell"
  local called, opened = 0, 0
  local removed, open_error
  local original_exec = rex.exec
  rex.exec = function(argv)
    assert(argv[1] == "/test/bin/milo" and argv[2] == "worktree-options" and argv[3] == "/my project")
    called = called + 1
    if #argv == 3 then
      return { ok = true, stdout = "project a:b\nworktree 2f6d61696e 6d61696e here\nworktree " .. hex .. " - -\n" }
    end
    assert(#argv == 5 and argv[4] == "a:b" and argv[5] == path)
    if removed then return { ok = false, stderr = "The worktree was removed.\n" } end
    return { ok = true, stdout = "" }
  end
  rex.session.new_window = function(args)
    assert(args.session_id == ctx.session_id and args.layout.flavor == terminal .. ".shell")
    assert(args.layout.options.cwd == path and next(args.layout.options, "cwd") == nil)
    opened = opened + 1
    if open_error then return nil, "Rex did not confirm the tab." end
    return { window_id = "window:new" }
  end
  local function pick(args)
    assert(#args.items == 2 and args.items[1].title == "main" and args.items[1].detail == "this checkout")
    assert(args.items[2].title == "Detached HEAD" and args.items[2].subtitle == path)
    return args.items[2].id
  end
  local function refuses(message, in_context)
    local done, err = pcall(open_worktree, in_context or ctx)
    assert(not done and err:find(message, 1, true), tostring(err))
    assert(opened == 0)
  end

  local picker = rex.ui.pick
  rex.ui.pick = nil
  refuses("This Rex version cannot open worktrees")
  rex.ui.pick = picker
  local listed = 0
  unanswered(function(reason, detail)
    pick_answer = no_pick(reason, detail)
    local done, result = pcall(open_worktree, ctx)
    listed = listed + 1
    -- The worktrees were listed once for the question, and none was checked or opened.
    assert(called == listed and opened == 0)
    return done, result
  end, "Choose the worktree in a connected Rex app.")
  pick_answer = function() return "/not offered" end
  refuses("not offered")
  pick_answer = pick
  removed = true
  refuses("worktree was removed")
  removed = false

  pick_answer = function(args)
    current.cwd = "/other cwd"
    return pick(args)
  end
  refuses("original shell changed")
  current.cwd = "/my project"
  pick_answer = function(args)
    shell.host_id = "host:other"
    return pick(args)
  end
  refuses("shell on this Rex host")
  shell.host_id = "host:local"

  pick_answer = nil
  local before = called
  refuses("Focus the shell", { session_id = ctx.session_id })
  refuses("Focus the shell", { block_id = shell.block_id })
  refuses("Focus the shell", { session_id = ctx.session_id, block_id = editor.block_id })
  route.foreground = { name = "ssh", cwd = "/my project" }
  refuses("Return to the local shell prompt")
  assert(called == before)
  route.foreground = current
  -- The quick terminal shows one tab, so a new one would open out of sight.
  session.label = "quick-terminal"
  refuses("The quick terminal shows only one tab, so Milo opened no worktree tab. Open it from a Rex window.")
  assert(called == before)
  session.label = "quick-terminal notes"

  pick_answer = function(args)
    window.focused_block_id = editor.block_id
    return pick(args)
  end
  open_worktree(ctx)
  assert(opened == 1 and called == before + 2 and window.focused_block_id == editor.block_id)
  session.label = nil
  open_error = true
  local done, err = pcall(open_worktree, ctx)
  assert(not done and err == "Rex did not confirm the tab." and opened == 2)
  rex.exec = original_exec
end
