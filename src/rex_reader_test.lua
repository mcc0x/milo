-- With Lua 5.1: lua src/rex_reader_test.lua src/rex_reader.lua src/rex_reader_close.lua
local reader = assert(loadfile(assert(arg[1])))
local close = assert(loadfile(assert(arg[2])))
local opened = {layer_id = "layer:new", block_ids = {"block:new"}}

local function attempt(result, previous, old_exists, preview_origin)
  local created, printed, closed
  setfenv(reader, {
    table = table,
    ipairs = ipairs,
    print = function(id) printed = id end,
    rex = {
      session_id = "session:test",
      block_id = "block:outline",
      args = {previous = previous, preview_origin = preview_origin, command = {"/tmp/milo", "view", "a.txt"}},
      session = {
        describe_block = function(args)
          assert(args.block_id == "block:outline")
          return {block = {window_id = "window:test"}}
        end,
        new_layer = function(args)
          assert(args.window_id == "window:test" and args.focus)
          local options = args.layout.block.options
          assert(options.shell == "none" and options.login == false)
          local command = options.command
          if preview_origin then
            assert(command[2] == "MILO_PREVIEW_SOURCE=session:test window:test shell block:attached-shell")
            assert(command[3] == "MILO_READER_FLOAT=session:test window:test block:outline")
            assert(command[4] == "/tmp/milo" and command[5] == "view" and command[6] == "a.txt")
          else
            assert(command[1] == "/tmp/milo" and command[2] == "view" and command[3] == "a.txt")
          end
          created = result
          return result
        end,
        close_layer = function() error("the old layer contains another pane") end,
      },
      call = function(method, args)
        assert(created == opened and not closed)
        assert(method == "block.close" and args.session_id == "session:test" and args.block_id == "block:old")
        -- A Reader Milo replaced is not something to bring back with Undo Close.
        assert(args.undoable == nil and args.undoable_for_secs == nil)
        closed = args.block_id
        if old_exists then return {} end
        return nil, "not_found"
      end,
    },
  })
  reader()
  assert(printed == (result == opened and "block:new" or nil))
  assert(closed == (result == opened and previous == "block:old" and "block:old" or nil))
end

attempt(opened, nil, false)
attempt(opened, "block:old", true)
attempt(opened, "block:old", false)
attempt(nil, "block:old", true)
attempt({layer_id = "layer:new", block_ids = {}}, "block:old", true)
attempt(opened, nil, false, "block:attached-shell")

local function attempt_close(overrides, should_close)
  local args = {session = "session:own", tab = "window:own", origin = "block:origin", caller = "block:reader",
    uid = 42, pid = 123}
  local peer = {kind = "peer", transport = overrides.transport or "unix", uid = 42}
  local flavor = "com.superlogical.terminal.shell"
  local reader_block = {block_id = args.caller, host_id = overrides.host or "local", flavor = flavor}
  local decoy = {block_id = "block:decoy", host_id = "local", flavor = flavor}
  local origin = {block_id = overrides.origin or args.origin, host_id = "local", flavor = flavor}
  local layers = {
    {kind = "tiled", blocks = {origin, decoy}},
    {kind = overrides.kind or "floating", blocks = {reader_block, {block_id = "block:neighbor", flavor = flavor}}},
  }
  local view = {session_id = args.session, active_window_id = "window:other",
    windows = {{window_id = overrides.tab or args.tab, focused_block_id = decoy.block_id, layers = layers}}}
  local process = {child = {pid = 81, user_id = 42}, foreground = {pid = overrides.pid or 123, user_id = 42}}
  local closed = false
  setfenv(close, { ipairs = ipairs, rex = {
    session_id = overrides.session or args.session,
    block_id = overrides.caller or args.caller,
    args = args,
    session = {view = function(a) assert(a.session_id == args.session); return view end},
    call = function(method, a)
      if method == "server.whoami" then return {principal = peer} end
      if method == "server.status" then return {host_id = "local"} end
      if method == "com.superlogical.terminal.process" then
        assert(a.session_id == args.session and a.block_id == args.caller)
        return not overrides.no_process and process or nil
      end
      assert(method == "block.close" and a.session_id == args.session and a.block_id == args.caller and a.keep_last)
      -- A Reader dismissed with q closes for good: Undo Close does not offer it.
      assert(a.undoable == nil and a.undoable_for_secs == nil)
      assert(not closed)
      closed = true
    end,
  }})
  close()
  assert(closed == should_close)
end

attempt_close({}, true)
attempt_close({kind = "tiled"}, false)
attempt_close({origin = "block:missing"}, false)
attempt_close({tab = "window:other"}, false)
attempt_close({session = "session:other"}, false)
attempt_close({caller = "block:other"}, false)
attempt_close({host = "remote"}, false)
attempt_close({transport = "tcp"}, false)
attempt_close({pid = 99}, false)
attempt_close({no_process = true}, false)
