-- Where titand is: its program, its sources and its socket.

local T = {}

-- The plugin's own folder. Installed from its repository, it holds
-- titand's sources too, which `:Titan build` builds there.
local ROOT = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h:h")

-- How :Titan build builds titand: in this plugin's own folder, as
-- published; nil when there's nothing to build from.
function T.buildable()
  if vim.fn.filereadable(ROOT .. "/Cargo.toml") == 1 and vim.fn.isdirectory(ROOT .. "/crates/titand") == 1 then
    return { cwd = ROOT, cmd = { "cargo", "build", "--release" } }
  end
end

-- titand as built in this plugin's own folder (`:Titan build`, or a plugin
-- manager's build step), else the one on the PATH.
function T.default_cmd()
  for _, profile in ipairs({ "release", "debug" }) do
    local built = ROOT .. "/target/" .. profile .. "/titand"
    if vim.fn.executable(built) == 1 then
      return { built }
    end
  end
  return { "titand" }
end

-- The socket when `socket` isn't set.
function T.default_socket()
  if vim.env.TITAND_SOCKET and vim.env.TITAND_SOCKET ~= "" then
    return vim.env.TITAND_SOCKET
  end
  local support = vim.env.TITAN_GPUI_SUPPORT_DIR
  if not support or support == "" then
    support = vim.fn.has("mac") == 1 and vim.fn.expand("~/Library/Application Support/Titan GPUI")
      or ((vim.env.XDG_DATA_HOME or vim.fn.expand("~/.local/share")) .. "/titan-gpui")
  end
  return support .. "/titand.sock"
end

return T
