-- :checkhealth titan: whether this Neovim has what titan.nvim needs. It
-- only looks: it builds, downloads and starts nothing, and says what to run.

local Config = require("titan.config")
local Rex = require("titan.rex")
local State = require("titan.state")
local Titand = require("titan.titand")
local Tools = require("titan.tools")

local H = {}
local health = vim.health

-- How to build titand and its helpers, as :Titan build does here.
local function build_advice()
  local how = Titand.buildable()
  if not how then
    return "Install titand, titan-mcp and titan-agentd together, in one folder"
  end
  return ("Build them: `:Titan build`, or `%s` in %s"):format(table.concat(how.cmd, " "), how.cwd)
end

-- The program `cmd` names (a list or a string) as a full path; nil when it
-- isn't there.
local function found(cmd)
  local exe = type(cmd) == "table" and cmd[1] or cmd
  if type(exe) ~= "string" or exe == "" then
    return nil
  end
  local path = vim.fn.exepath(exe)
  return path ~= "" and path or nil
end

local function check_neovim()
  health.start("Neovim")
  local v = vim.version()
  local version = ("%d.%d.%d"):format(v.major, v.minor, v.patch)
  if vim.fn.has("nvim-0.11") == 0 then
    health.error(("Neovim %s: titan.nvim needs 0.11 or newer"):format(version))
  else
    health.ok("Neovim " .. version)
  end
  if vim.fn.has("nvim-0.12") == 0 then
    health.info("Neovim 0.12 shows titand's build as a progress message; this one says when it starts and ends")
  end
  if vim.fn.has("nvim-0.13") == 0 then
    health.info("Pictures in the feed and :bcd (only the feed and prompt follow a session's folder) need Neovim 0.13")
  end
end

-- cargo, which only matters while titand isn't built.
local function check_cargo(built, how)
  local cargo = found("cargo")
  if built then
    health.info(cargo and ("cargo: " .. cargo .. " (to rebuild after an update)") or "cargo isn't installed; titand is built, so it isn't needed")
  elseif not how then
    return
  elseif cargo then
    health.ok("cargo: " .. cargo .. " (titand is built when first used)")
  else
    health.error("titand isn't built, and building it needs Rust's cargo", { "Install Rust: https://rustup.rs", "then `:Titan build`" })
  end
end

-- titan-mcp and titan-agentd, which titand finds beside itself.
local function check_helpers(exe)
  local dir = (vim.env.TITAN_GPUI_BIN ~= nil and vim.env.TITAN_GPUI_BIN ~= "") and vim.env.TITAN_GPUI_BIN
    or vim.fn.fnamemodify(vim.fn.resolve(exe), ":h")
  local helpers = {
    { "titan-mcp", "Titan's tools for its sessions (workers, past sessions) are missing" },
    { "titan-agentd", "sessions run inside titand and stop when it restarts" },
  }
  for _, h in ipairs(helpers) do
    local path = dir .. "/" .. h[1]
    if vim.fn.executable(path) == 1 then
      health.ok(h[1] .. ": " .. path)
    else
      health.warn(("%s isn't beside titand (%s): %s"):format(h[1], dir, h[2]), { build_advice() })
    end
  end
end

-- Whether titand answers on its socket now, and the socket.
local function answering()
  local socket = Config.values.socket or Titand.default_socket()
  if State.pipe then
    return true, socket
  end
  local ok, chan = pcall(vim.fn.sockconnect, "pipe", socket, { rpc = false })
  if ok and chan > 0 then
    vim.fn.chanclose(chan)
    return true, socket
  end
  return false, socket
end

local function check_socket(up, socket)
  if up then
    health.ok("titand answers at " .. socket)
  elseif Config.values.cmd then
    health.info("Nothing answers at " .. socket .. " yet: titan.nvim starts titand when you first use it")
  else
    health.warn("Nothing answers at " .. socket .. ", and cmd = false: start titand yourself")
  end
end

-- The titand program `cmd` names, when it isn't there.
local function check_missing(cmd, how, up)
  if how then
    local said = "titand isn't built here yet: titan.nvim builds it when first used"
    if up then
      return health.info(said .. " (the titand on the socket serves this Neovim meanwhile)")
    end
    return health.warn(said, { "Or now: `:Titan build`" })
  end
  local named = type(cmd) == "table" and table.concat(cmd, " ") or tostring(cmd)
  local advice = { "Put titand on your PATH, or set `cmd` to its full path" }
  if up then
    return health.warn(("titand (%s) isn't there: titan.nvim can't start it again"):format(named), advice)
  end
  health.error(("titand (%s) isn't there"):format(named), advice)
end

local function check_titand()
  health.start("titand")
  local cmd = Config.values.cmd
  local exe = cmd and found(cmd)
  local how = Titand.buildable()
  local up, socket = answering()
  if not cmd then
    health.info("cmd = false: titan.nvim doesn't start titand")
  elseif exe then
    health.ok("titand: " .. exe)
  else
    check_missing(cmd, how, up)
  end
  check_cargo(exe ~= nil, how)
  if exe then
    check_helpers(exe)
  end
  check_socket(up, socket)
end

local function check_claude()
  health.start("Claude Code")
  local claude = found("claude")
  if claude then
    health.ok("claude: " .. claude)
  else
    health.error("claude isn't on the PATH: titand runs it for each session", { "Install Claude Code: https://claude.com/claude-code" })
  end
end

-- The agents :Titan can start instead of Claude: fine without them.
local function check_agents()
  health.start("Other agents")
  for _, a in ipairs({
    { "antigravity", "agy", "antigravity.google" },
    { "mistral", "vibe-acp", "docs.mistral.ai/vibe/code/cli" },
  }) do
    local path = found(a[2])
    health.info(path and (":Titan %s: %s"):format(a[1], path) or (":Titan %s needs `%s`, which isn't on the PATH: %s"):format(a[1], a[2], a[3]))
  end
end

-- A program :Titan tools pins: there, and at the pinned version.
local function check_tool(name, missing)
  if not Tools.path(name) then
    return health.warn(missing, { "`:Titan tools` downloads it" })
  end
  if Tools.current(name) then
    health.ok(("%s: %s (%s)"):format(name, Tools.path(name), Tools.pins[name].tag))
  else
    health.warn(name .. " is older than the version titan.nvim pins (" .. Tools.pins[name].tag .. ")", { "`:Titan tools` updates it" })
  end
end

local function check_reader()
  local reader = Config.values.reader
  if not reader then
    return health.info("reader = false: R opens no reader")
  end
  if reader == "mdd" and Tools.path("mdd") then
    return check_tool("mdd")
  end
  local exe = found(reader)
  if exe then
    health.ok("Reader: " .. exe)
  elseif reader == "mdd" then
    check_tool("mdd", "mddog's reader (mdd) isn't installed: R and the mddog view can't open")
  else
    health.warn(("The reader (%s) isn't on the PATH: R can't open it"):format(reader))
  end
end

local function check_beside()
  health.start("Beside Neovim")
  check_reader()
  if vim.g.neorex == true then
    check_tool("neorex", "neorex runs this Neovim, but not one :Titan tools installed")
  else
    health.info("Not under neorex: its panes and the mddog view are off")
  end
  local rex = Rex.exe()
  if rex then
    health.ok("Rex: " .. rex)
  else
    health.info("Rex isn't installed: shells open in tmux, and the reader in tmux, kitty or WezTerm")
  end
  if vim.fn.has("mac") == 1 then
    if found("terminal-notifier") then
      health.ok("terminal-notifier: notifications can be clicked")
    else
      health.warn("terminal-notifier isn't installed: notifications can't be clicked", { "`brew install terminal-notifier`" })
    end
  end
end

local function check_setup()
  health.start("setup()")
  local unknown = {}
  for name in pairs(Config.values) do
    if not Config.known[name] then
      unknown[#unknown + 1] = name
    end
  end
  table.sort(unknown)
  if #unknown == 0 then
    health.ok("Every option is one titan.nvim knows")
  else
    health.warn("Options titan.nvim doesn't know: " .. table.concat(unknown, ", "), { "Check their names in the README" })
  end
end

function H.check()
  check_neovim()
  check_titand()
  check_claude()
  check_agents()
  check_beside()
  check_setup()
end

return H
