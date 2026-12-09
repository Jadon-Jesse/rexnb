-- Development harness for sessions on other hosts. Run it against a host
-- with -S: the Lua runs here and its Rex calls go to that host, as when the
-- Rex app runs an action for a session on another host. It uses the rexnb
-- program installed there (./install.sh --host HOST) and its default notes.
--
--   rex -S HOST do -s SESSION dev/try-remote.lua --action rexnb_view
local root = debug.getinfo(1, "S").source:gsub("^@", ""):match("^(.*)/dev/[^/]*$") or "."
dofile(root .. "/lua/rexnb.lua").setup{}
