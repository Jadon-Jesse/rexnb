-- Development harness: loads rexnb against a scratch data directory, so
-- testing never touches real notes or init.lua.
--
--   cargo build --release
--   rex do -s SESSION dev/try.lua --action rexnb_view
local root = debug.getinfo(1, "S").source:gsub("^@", ""):match("^(.*)/dev/[^/]*$") or "."
local rexnb = dofile(root .. "/lua/rexnb.lua")
rexnb.setup{ bin = root .. "/target/release/rexnb", dir = "/tmp/rexnb-dev" }
