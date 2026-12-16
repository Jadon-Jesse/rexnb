-- rexnb: session notes for Rex.
--
-- One note per session, in a floating pane a keystroke away:
--
--   View Session Notes   cmd+'        opens the note, or focuses it; the key again hides it
--   Hide Session Notes                 hides it
--   Session Note         shift+cmd+'  adds a note to Next, with the time, without opening anything
--
-- Only ever the session you're in: nothing here reaches into another
-- session's note. A note outlives its session, as a file on disk.
--
-- Load it from ~/.config/rex/init.lua:
--
--   local ok, rexnb = pcall(dofile, "/path/to/rexnb/lua/rexnb.lua")
--   if ok then ok, rexnb = pcall(rexnb.setup, {}) end
--   if not ok then rex.log("warn", "rexnb: " .. tostring(rexnb)) end
--
-- setup takes (all optional):
--   keys       = { view = "cmd+'", note = "shift+cmd+'" }   false turns a key off
--   editor     = "nvim" or { "code", "--wait" }   the editor ⌃O opens (default: $VISUAL/$EDITOR)
--   open_in    = "rexnb" or "editor"              what View opens the note in
--   appearance = "dark" or "light"
--   mouse      = false                            click to place the cursor, scroll with the wheel
--   bin, dir                                      the rexnb program and the notes, if not in
--                                                 ~/.local/bin and ~/.local/share/rexnb
--
-- Hosts. When you use a session on another host, Rex runs these actions here,
-- on your own Mac, but their Rex calls go to that host, and the note pane
-- runs there. So a note always lives on the machine its session runs on, and
-- this file never reads or writes a note itself: everything goes through the
-- rexnb program on the session's host. A Session Note runs `rexnb add` in a
-- short-lived hidden block there, under the note's
-- lock, and only report success once the note is on disk; an open note pane
-- is then sent a message through its terminal to look again. Each host needs
-- only the rexnb program; see install.sh --host.
--
-- Panes. A pane is rexnb's only when rexnb is running in it, or when it is
-- the block rexnb recorded as the session's note pane and came back from a
-- server restart as an idle shell. A label like "✎ …" only helps find
-- candidates: any other pane is left alone, whatever it's called.
--
-- Hiding detaches the note pane: it keeps running, out of every window, and
-- nothing is left on screen (a minimized pane would leave a capsule over the
-- terminal). Showing places it again, in the tab you're in.

local M = {}

local TERMINAL = "com.superlogical.terminal"
local SHELL = TERMINAL .. ".shell"
local MARK = "✎ " -- a note pane's label: "✎ <session name>"
local SLOT = "rexnb:slot" -- a placeholder that holds a new layer open
local TASK = "rexnb:task" -- a short-lived block running rexnb on the host
local CATEGORY = "Session Notes"
local HOME = os.getenv("HOME") or ""
local NARROW = 110

-- A paste that starts with this carries a message for the note pane, not
-- text (see src/app.rs). U+F8FF, private use, twice around "rexnb".
local MAGIC = "\239\163\191rexnb\239\163\191"

-- The pane's own colours, so its edges match what the program draws.
local THEMES = {
  dark = { background = "#0F1115", foreground = "#E6E8EE", cursor = "#6EE7B7", scheme = "dark" },
  light = { background = "#FAFAF7", foreground = "#1E2128", cursor = "#0E9F6E", scheme = "light" },
}

-- Starts rexnb on the session's host: from the path given, else that host's
-- ~/.local/bin, saying so plainly when it isn't installed there.
local LAUNCH = [[
b="$1"; shift
[ -n "$b" ] || b="$HOME/.local/bin/rexnb"
if [ ! -x "$b" ]; then
  printf '\n  \342\234\216 rexnb is not installed on %s.\n\n  From the Mac with the rexnb folder, run:\n    ./install.sh --host <this host>\n' "$(hostname)"
  sleep 10
  exit 3
fi
exec "$b" "$@"
]]

-- Runs one rexnb command on the session's host and marks the end of its
-- output. The block closes by itself if nobody reads it.
local TASK_SCRIPT = [[
b="$1"; shift
[ -n "$b" ] || b="$HOME/.local/bin/rexnb"
if [ -x "$b" ]; then "$b" "$@" 2>&1; c=$?; else echo "rexnb is not installed on $(hostname)"; c=127; fi
printf '\n--rexnb-done:%s\n' "$c"
sleep 20
]]

local cfg = {}

---------------------------------------------------------------- small helpers

local function read_file(path)
  local f = io.open(path, "r")
  if not f then return nil end
  local s = f:read("*a")
  f:close()
  return s
end

local function trim(s)
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function fail(message)
  error("rexnb: " .. tostring(message), 0)
end

local function shell_quote(s)
  if s:match("^[%w%._/%-=:@+,]+$") then return s end
  return "'" .. s:gsub("'", "'\\''") .. "'"
end

local function ago(t)
  local s = os.time() - (t or 0)
  if s < 60 then return "just now" end
  if s < 3600 then return math.floor(s / 60) .. "m ago" end
  if s < 86400 then return math.floor(s / 3600) .. "h ago" end
  if s < 14 * 86400 then return math.floor(s / 86400) .. "d ago" end
  return math.floor(s / (7 * 86400)) .. "w ago"
end

-- Waits a little. Config actions have no rex.sleep, and this runs here, on
-- your own machine, which is fine for a pause.
local function nap(seconds)
  rex.exec({ "sleep", tostring(seconds) }, { timeout = 2 })
end

local function theme()
  return THEMES[cfg.appearance] or THEMES.dark
end

-- This device's offset from UTC, in seconds (daylight saving included). The
-- note pane may run on a host in another zone; log times use yours.
local function utc_offset()
  local now = os.time()
  local here, utc = os.date("*t", now), os.date("!*t", now)
  utc.isdst = here.isdst
  return os.time(here) - os.time(utc)
end

---------------------------------------------------------------- the host

local function terminal_call(sid, block_id, method, args)
  return rex.call(TERMINAL .. "." .. method, { session_id = sid, block_id = block_id, args = args or {} })
end

local function with_bin(script, args)
  local argv = { "/bin/sh", "-c", script, "rexnb", cfg.bin or "" }
  for _, a in ipairs(args) do argv[#argv + 1] = a end
  return argv
end

local function dir_args(args)
  if cfg.dir then
    args[#args + 1] = "--dir"
    args[#args + 1] = cfg.dir
  end
  return args
end

-- Runs `rexnb <args>` on the session's host, in a hidden block, and returns
-- what it printed.
local function host_run(sid, args)
  local b, err = rex.session.new_block{
    session_id = sid,
    flavor = SHELL,
    label = TASK,
    options = { shell = "none", login = false, command = with_bin(TASK_SCRIPT, dir_args(args)),
      exit = { on_completion = true } },
  }
  if not b then fail(err) end
  local out, code
  for i = 1, 80 do
    local f = terminal_call(sid, b.block_id, "format", { format = "text", unwrap = true, trim = true })
    local text = f and f.content
    local c = text and text:match("\n%-%-rexnb%-done:(%d+)")
    if c then
      out, code = text:match("^(.-)\n%-%-rexnb%-done:") or "", tonumber(c)
      break
    end
    nap(i < 10 and 0.03 or 0.1)
  end
  rex.call("block.close", { session_id = sid, block_id = b.block_id })
  if not out then fail("rexnb didn't answer on this session's host") end
  if code ~= 0 then
    local why = trim(out):gsub("^rexnb: ", "")
    fail(why ~= "" and why or ("exited with " .. code))
  end
  return out
end

---------------------------------------------------------------- names

-- The last six characters of a session ID, as `rex ls` shows it.
local function short_id(sid)
  return sid:sub(-6)
end

-- Labels in use, for telling sessions with the same name apart:
-- lowercased label -> how many sessions have it.
local function label_counts(sessions)
  local counts = {}
  for _, s in ipairs(sessions or {}) do
    local key = (s.label or ""):lower()
    counts[key] = (counts[key] or 0) + 1
  end
  return counts
end

-- A note's name is its session's: the label, and, when another session has
-- the same label, the short ID that tells them apart, as Rex itself does.
-- Returns the label and the short ID (or nil).
local function naming(sid, label, counts)
  if not counts then
    counts = label_counts((rex.call("session.list", {}) or {}).sessions)
  end
  local shared = (counts[(label or ""):lower()] or 0) > 1
  return label, shared and short_id(sid) or nil
end

-- A long label is shortened, never the short ID after it: that is what tells
-- two sessions with the same long name apart. (Rex allows 128 characters in a
-- pane's label.)
local LABEL_MAX = 80
local function display_name(label, short)
  if not label or label == "" then label = "Session" end
  local out, n = {}, 0
  for ch in label:gmatch("[%z\1-\127\194-\244][\128-\191]*") do
    n = n + 1
    if n > LABEL_MAX then out[#out + 1] = "…" break end
    out[#out + 1] = ch
  end
  label = table.concat(out)
  if short then return label .. " · " .. short end
  return label
end

---------------------------------------------------------------- context

local function file_path(pwd)
  if not pwd or pwd == "" then return nil end
  local path = pwd:match("^file://[^/]*(/.*)$") or pwd
  return (path:gsub("%%(%x%x)", function(h) return string.char(tonumber(h, 16)) end))
end

-- The folder the pane is in: what its shell reported, or its program's.
local function block_cwd(sid, block_id)
  local r = terminal_call(sid, block_id, "pwd")
  local path = r and file_path(r.pwd)
  if path then return path end
  local p = terminal_call(sid, block_id, "process")
  return p and p.foreground and p.foreground.cwd or nil
end

---------------------------------------------------------------- note panes
--
-- Which panes are rexnb's. A label can be anyone's, so it only helps find
-- candidates. A pane is treated as rexnb's only when rexnb is running in it,
-- or when it is the very block rexnb recorded as this session's note pane
-- and is now an idle shell: a note pane that came back from a server restart
-- (block IDs survive one). Anything else is left alone, whatever its label:
-- never closed, moved, hidden or sent a message.

local function has_mark(block)
  return type(block.label) == "string" and block.label:sub(1, #MARK) == MARK
end

local function process(sid, block_id)
  return terminal_call(sid, block_id, "process")
end

-- rexnb is running in the pane.
local function live(p)
  return p ~= nil and p.child ~= nil and p.child.name == "rexnb"
end

-- The file name a session's note is kept under (as rexnb names it).
local function key_of(sid)
  return (sid:gsub("^session:", ""):gsub("[^%w%-_]", "_"))
end

-- rexnb is running in the pane, and it holds this session's note: a note
-- pane runs in a folder named for its session (…/panes/<session>), and Rex
-- reports every pane's folder. Another session's note pane is rexnb, but not
-- this session's, and is left alone.
local function owned(p, sid)
  local cwd = live(p) and p.child.cwd or nil
  local tail = "/panes/" .. key_of(sid)
  return type(cwd) == "string" and cwd:sub(-#tail) == tail
end

-- Nothing runs in the pane but its own program: an idle shell.
local function idle(p)
  return p ~= nil and p.child ~= nil and p.foreground ~= nil and p.child.pid == p.foreground.pid
end

-- Placed panes labelled like notes. Check ownership before using one.
local function placed_notes(view)
  local found = {}
  for _, w in ipairs(view.windows or {}) do
    for _, layer in ipairs(w.layers or {}) do
      for _, b in ipairs(layer.blocks or {}) do
        if has_mark(b) then
          found[#found + 1] = { block = b, window = w, layer = layer }
        end
      end
    end
  end
  return found
end

-- Include detached panes when looking for the session's running note.
local function candidates(sid, view)
  local found, placed = placed_notes(view), {}
  for _, c in ipairs(found) do placed[c.block.block_id] = true end
  local list = rex.session.list_blocks{ session_id = sid }
  for _, b in ipairs(list and list.blocks or {}) do
    if has_mark(b) and not placed[b.block_id] and b.placement ~= "placed" then
      found[#found + 1] = { block = b }
    end
  end
  for _, c in ipairs(found) do
    c.p = process(sid, c.block.block_id)
  end
  return found
end

-- The block this session's note pane last ran in, as rexnb recorded it on
-- the session's host; nil if none, or if the host can't say.
local function recorded_pane(sid)
  local ok, out = pcall(host_run, sid, { "pane", "--session", sid })
  if not ok then return nil end
  local answer = rex.json.decode(out:match("{.*}") or "") or {}
  return type(answer.pane) == "string" and answer.pane or nil
end

-- Sorts candidates into this session's note panes, best first (shown in
-- `window`, then shown elsewhere, then hidden), and leftovers from a server
-- restart. Everything else is dropped, and so left alone.
local function sort_out(sid, cands, window)
  local panes, maybe, leftovers = {}, {}, {}
  for _, c in ipairs(cands) do
    if owned(c.p, sid) then
      panes[#panes + 1] = c
    elseif not live(c.p) and idle(c.p) then
      maybe[#maybe + 1] = c
    end
  end
  if #maybe > 0 then
    local mine = recorded_pane(sid)
    for _, c in ipairs(maybe) do
      if mine and c.block.block_id == mine then leftovers[#leftovers + 1] = c end
    end
  end
  local function rank(c)
    if c.window and c.window.window_id == window.window_id and c.layer.kind == "floating" then return 1 end
    if c.window then return 2 end
    return 3
  end
  table.sort(panes, function(x, y) return rank(x) < rank(y) end)
  return panes, leftovers
end

local function send(sid, block_id, msg)
  terminal_call(sid, block_id, "write", { data = "\27[200~" .. MAGIC .. rex.json.encode(msg) .. "\27[201~" })
end

local function window_of(view, block_id)
  if not block_id then return nil end
  for _, w in ipairs(view.windows or {}) do
    for _, layer in ipairs(w.layers or {}) do
      for _, b in ipairs(layer.blocks or {}) do
        if b.block_id == block_id then return w end
      end
    end
  end
  return nil
end

local function active_window(view)
  for _, w in ipairs(view.windows or {}) do
    if w.window_id == view.active_window_id then return w end
  end
  return (view.windows or {})[1]
end

local function set_state(sid, layer_id, state, focus)
  local r, err = rex.call("session.set_layer_state", {
    session_id = sid, layer_id = layer_id, state = state, focus = focus or nil,
  })
  if not r then fail(err) end
end

local function detach(sid, block_id)
  local r, err = rex.session.detach_block{ session_id = sid, block_id = block_id }
  if not r then fail(err) end
end

---------------------------------------------------------------- where it goes

-- Where you last had the note, kept apart for narrow and wide windows so a
-- phone-sized window doesn't decide where it opens on a big screen. This is
-- a preference of this device, so it is kept here, not on the host.
local state_loaded, saved_bounds = false, {}

local function state_path()
  return cfg.state_dir .. "/state.json"
end

local function sane(b)
  if type(b) ~= "table" or #b ~= 4 then return false end
  for i = 1, 4 do
    if type(b[i]) ~= "number" or b[i] ~= b[i] or b[i] < 0 or b[i] > 1 then return false end
  end
  return b[3] >= 0.1 and b[4] >= 0.15 and b[1] + b[3] <= 1.0001 and b[2] + b[4] <= 1.0001
end

-- Bumped when the default size changes, so sizes remembered from the old
-- default give way to the new one, once; sizes you set after that stay.
local STATE_VERSION = 2

local function load_state()
  if state_loaded then return end
  state_loaded = true
  local st = rex.json.decode(read_file(state_path()) or "") or {}
  if st.version ~= STATE_VERSION then return end
  for _, class in ipairs({ "wide", "narrow" }) do
    if type(st[class]) == "table" and sane(st[class].bounds) then saved_bounds[class] = st[class].bounds end
  end
end

-- How many columns wide and rows tall the window is, from one of its tiled
-- panes.
local function window_size(sid, window)
  for _, layer in ipairs(window.layers or {}) do
    if layer.kind == "tiled" and layer.layout then
      local node = layer.layout
      while node and not node.block_id do
        node = node.split and node.split.before
      end
      if node and node.rect and node.rect[3] and node.rect[3] > 0 then
        local size = terminal_call(sid, node.block_id, "size")
        if size and size.columns then
          local rows = size.rows and node.rect[4] and node.rect[4] > 0 and size.rows / node.rect[4] or nil
          return size.columns / node.rect[3], rows
        end
      end
    end
  end
  return nil
end

local function class_of(sid, window)
  local cols, rows = window_size(sid, window)
  return (cols and cols < NARROW) and "narrow" or "wide", cols, rows
end

local made_state_dir = false
local function remember_bounds(sid, window, b)
  load_state()
  if not sane(b) then return end
  local class = class_of(sid, window)
  local old = saved_bounds[class]
  if old and math.abs(old[1] - b[1]) + math.abs(old[2] - b[2])
      + math.abs(old[3] - b[3]) + math.abs(old[4] - b[4]) < 0.001 then
    return
  end
  saved_bounds[class] = { b[1], b[2], b[3], b[4] }
  if not made_state_dir then
    rex.exec({ "mkdir", "-p", "-m", "700", cfg.state_dir }, { timeout = 5 })
    made_state_dir = true
  end
  local st = { version = STATE_VERSION }
  for k, v in pairs(saved_bounds) do st[k] = { bounds = v } end
  local f = io.open(state_path(), "w")
  if f then
    f:write(rex.json.encode(st))
    f:close()
  end
end

local function round(x)
  return math.floor(x * 10000 + 0.5) / 10000
end

local function clamp(x, lo, hi)
  return math.max(lo, math.min(hi, x))
end

-- The note's default place: sized for its content, not the screen. In a
-- wide window, about 64 columns by 24 rows in the top-right corner (kept
-- between 28% and 40% of the width and 35% and 55% of the height); in a
-- narrow one, nearly the full width but half the height.
local NOTE_COLUMNS, NOTE_ROWS = 64, 24
local function default_bounds(cols, rows)
  if cols and cols < NARROW then return { 0.03, 0.04, 0.94, 0.5 } end
  local w = cols and clamp(NOTE_COLUMNS / cols, 0.28, 0.40) or 0.34
  local h = rows and clamp(NOTE_ROWS / rows, 0.35, 0.55) or 0.45
  return { round(1 - w - 0.012), 0.03, round(w), round(h) }
end

-- Opens a floating layer at the place for this window, trying the default
-- place if the remembered one doesn't fit.
local function new_layer(sid, window, layout, focus)
  load_state()
  local class, cols, rows = class_of(sid, window)
  local function try(bounds)
    return rex.session.new_layer{
      session_id = sid, window_id = window.window_id, bounds = bounds, focus = focus, layout = layout,
    }
  end
  local r, err = try(saved_bounds[class] or default_bounds(cols, rows))
  if not r and saved_bounds[class] then r, err = try(default_bounds(cols, rows)) end
  if not r then fail(err) end
  return r
end

---------------------------------------------------------------- showing and hiding

local function open_args(sid, label, short, cwd)
  local a = { "open", "--session", sid, "--theme", cfg.appearance, "--utc-offset", tostring(utc_offset()) }
  if label and label ~= "" then a[#a + 1] = "--label"; a[#a + 1] = label end
  if short then a[#a + 1] = "--short"; a[#a + 1] = short end
  if cwd and cwd ~= "" then a[#a + 1] = "--cwd"; a[#a + 1] = cwd end
  if cfg.editor then a[#a + 1] = "--editor"; a[#a + 1] = cfg.editor end
  if cfg.open_in == "editor" then a[#a + 1] = "--open-in"; a[#a + 1] = "editor" end
  if cfg.mouse then a[#a + 1] = "--mouse" end
  return dir_args(a)
end

local function create(sid, window, label, short, cwd)
  local layout = { block = {
    flavor = SHELL,
    label = MARK .. display_name(label, short),
    options = {
      shell = "none", login = false,
      command = with_bin(LAUNCH, open_args(sid, label, short, cwd)),
      theme = theme(),
      exit = { on_completion = true },
    },
  } }
  return new_layer(sid, window, layout, true)
end

-- Puts a hidden (detached) note pane back, floating in `window`: a
-- placeholder opens the layer where the note goes, the note moves in beside
-- it, and the placeholder closes, leaving the note alone in its layer.
local function place(sid, window, block_id)
  local slot = new_layer(sid, window, { block = {
    flavor = SHELL, label = SLOT,
    options = { shell = "none", login = false, command = { "/bin/sleep", "20" }, theme = theme(),
      exit = { on_completion = true } },
  } }, false)
  local anchor = slot.block_ids[1]
  local moved, err = rex.session.move_block{
    session_id = sid, block_id = block_id, anchor_block_id = anchor,
    direction = "horizontal", side = "after", ratio = 0.01,
  }
  rex.call("block.close", { session_id = sid, block_id = anchor })
  if not moved then fail(err) end
  rex.session.focus_block{ session_id = sid, block_id = block_id }
end

-- Only one rexnb command runs per session at a time: a double press can't
-- act on a view that is already out of date.
local busy = {}
local function guarded(sid, fn)
  if busy[sid] then return { busy = true } end
  busy[sid] = true
  local ok, result = pcall(fn)
  busy[sid] = nil
  if not ok then error(result, 0) end
  return result
end

-- The note pane to use. A second note pane of this session is closed (rexnb
-- saves when its pane closes), and so is a leftover from a server restart.
-- Nothing else is touched.
local function choose(sid, cands, window)
  local panes, leftovers = sort_out(sid, cands, window)
  for i = 2, #panes do
    rex.call("block.close", { session_id = sid, block_id = panes[i].block.block_id })
  end
  for _, c in ipairs(leftovers) do
    rex.call("block.close", { session_id = sid, block_id = c.block.block_id })
  end
  return panes[1]
end

-- Shows the session's note in the tab you're in, focused. With toggle, a
-- note that already has focus is hidden instead (the View key).
local function view_notes(sid, from_block, toggle)
  return guarded(sid, function()
    local view, err = rex.session.view{ session_id = sid }
    if not view then fail(err) end
    local window = window_of(view, from_block) or active_window(view)
    if not window then fail("this session has no tabs") end

    local notes = candidates(sid, view)
    local keep = choose(sid, notes, window)
    local id = keep and keep.block.block_id
    local here = keep and keep.window and keep.window.window_id == window.window_id and keep.layer.kind == "floating"
    if here and keep.layer.state ~= "minimized" and toggle and window.focused_block_id == id then
      remember_bounds(sid, window, keep.layer.bounds)
      detach(sid, id)
      return { hidden = id }
    end

    local from_note = false
    for _, n in ipairs(notes) do
      if n.block.block_id == from_block and live(n.p) then from_note = true end
    end
    local came_from = (from_block and not from_note) and from_block or nil
    local cwd = came_from and block_cwd(sid, came_from) or nil

    local label, short = naming(sid, view.label)
    if not keep then
      local r = create(sid, window, label, short, cwd)
      return { opened = r.block_ids[1] }
    end
    -- The pane's own terminal is only ever rexnb's (your editor opens in a
    -- pane of its own), so a message can't reach anything else.
    send(sid, id, { op = "ctx", session = sid, label = label, short = short, cwd = cwd, utc_offset = utc_offset() })

    if here and keep.layer.state == "minimized" then
      set_state(sid, keep.layer.layer_id, "normal", true)
      return { shown = id }
    end
    if here then
      remember_bounds(sid, window, keep.layer.bounds)
      set_state(sid, keep.layer.layer_id, "normal", true)
      return { shown = id }
    end
    if keep.window then
      -- In another tab, or tiled into a layout: bring it here.
      if keep.layer.kind == "floating" and keep.layer.state ~= "minimized" then
        remember_bounds(sid, keep.window, keep.layer.bounds)
      end
      detach(sid, id)
    end
    place(sid, window, id)
    return { shown = id }
  end)
end

-- Puts the session's note panes away. Only this session's own.
local function hide_notes(sid)
  return guarded(sid, function()
    local view, err = rex.session.view{ session_id = sid }
    if not view then fail(err) end
    local hidden = 0
    for _, c in ipairs(candidates(sid, view)) do
      if c.window and owned(c.p, sid) then
        if c.layer.kind == "floating" and c.layer.state ~= "minimized" then
          remember_bounds(sid, c.window, c.layer.bounds)
        end
        detach(sid, c.block.block_id)
        hidden = hidden + 1
      end
    end
    return { hidden = hidden }
  end)
end

-- The name this session's note goes by, for the Session Note prompt.
local function note_name(sid)
  local sessions = (rex.call("session.list", {}) or {}).sessions or {}
  for _, s in ipairs(sessions) do
    if s.session_id == sid then
      return display_name(naming(sid, s.label, label_counts(sessions)))
    end
  end
  return "this session"
end

-- Adds a note to Next. It is written by
-- `rexnb add` on the session's host, under the note's lock, and this reports
-- success only once it is on disk; a failure is an error to whoever asked.
-- A placed note pane refreshes immediately. A detached pane refreshes
-- when shown. The editor has its own block and receives no refresh message.
local function add_note(sid, text)
  host_run(sid, { "add", "--session", sid, "--text", text, "--utc-offset", tostring(utc_offset()) })
  local view = rex.session.view{ session_id = sid }
  if view then
    for _, c in ipairs(placed_notes(view)) do
      local id = c.block.block_id
      if owned(process(sid, id), sid) then
        send(sid, id, { op = "sync", session = sid })
      end
    end
  end
  return { added = true }
end

---------------------------------------------------------------- setup

local function default_state_dir()
  local d = os.getenv("REXNB_DIR")
  if d and d ~= "" then return d end
  local x = os.getenv("XDG_DATA_HOME")
  if x and x:sub(1, 1) == "/" then return x .. "/rexnb" end
  return HOME .. "/.local/share/rexnb"
end

function M.setup(opts)
  opts = opts or {}
  local keys = opts.keys or {}
  local editor = opts.editor
  if type(editor) == "table" then
    local words = {}
    for _, w in ipairs(editor) do words[#words + 1] = shell_quote(tostring(w)) end
    editor = table.concat(words, " ")
  end
  cfg = {
    bin = (type(opts.bin) == "string" and opts.bin ~= "") and opts.bin or nil,
    dir = (type(opts.dir) == "string" and opts.dir ~= "") and opts.dir or nil,
    -- Where the pane goes is kept with the notes when they're elsewhere.
    state_dir = (type(opts.dir) == "string" and opts.dir ~= "") and opts.dir or default_state_dir(),
    editor = (type(editor) == "string" and editor ~= "") and editor or nil,
    open_in = opts.open_in == "editor" and "editor" or "rexnb",
    appearance = opts.appearance == "light" and "light" or "dark",
    mouse = opts.mouse == true,
  }

  rex.action{
    name = "rexnb_view",
    title = "View Session Notes",
    description = "Open this session's notes. The key hides them again.",
    category = CATEGORY,
    keywords = "rexnb notes note sticky resume session view open show",
    run = function(ctx)
      if not ctx.session_id then fail("no session") end
      return view_notes(ctx.session_id, ctx.block_id, ctx.origin == "key")
    end,
  }

  rex.action{
    name = "rexnb_hide",
    title = "Hide Session Notes",
    description = "Put this session's notes away. ⌘' brings them back where you are.",
    category = CATEGORY,
    keywords = "rexnb notes note sticky session hide minimize close",
    run = function(ctx)
      if not ctx.session_id then fail("no session") end
      return hide_notes(ctx.session_id)
    end,
  }

  rex.action{
    name = "rexnb_note",
    title = "Session Note",
    description = "Add a note to this session's notes, without opening them.",
    category = CATEGORY,
    keywords = "rexnb note jot log entry add session",
    args = { text = "string?" },
    run = function(ctx, args)
      local sid = ctx.session_id
      if not sid then fail("no session") end
      local text = args.text
      if text == nil then
        local name = note_name(sid)
        text = rex.ui.input{
          title = "Session Note · " .. name,
          placeholder = "A note for " .. name .. ". It goes in Next, with the time.",
          confirm = "Add to " .. name,
        }
        if text == nil then return nil end
      end
      text = trim(tostring(text))
      if text == "" then return nil end
      return guarded(sid, function() return add_note(sid, text) end)
    end,
  }

  local view_key = keys.view == nil and "cmd+'" or keys.view
  local note_key = keys.note == nil and "shift+cmd+'" or keys.note
  if view_key then rex.bind(view_key, "rexnb_view") end
  if note_key then rex.bind(note_key, "rexnb_note") end
  return M
end

return M
