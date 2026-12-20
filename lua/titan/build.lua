-- :Titan build: titand, titan-mcp and titan-agentd, built in the plugin's
-- folder (`cargo build --release`), as when it's first used; after an
-- update, then :Titan restart.

local Config = require("titan.config")
local State = require("titan.state")
local Titand = require("titan.titand")

local B = {}

-- What to run once the build going is done; nil when none is.
local building

-- Builds it; `done` runs once it's built.
function B.build(done)
  local how = Titand.buildable()
  if not how then
    return vim.notify("Titan: this copy of the plugin has no titand sources to build", vim.log.levels.ERROR)
  end
  if vim.fn.executable("cargo") == 0 then
    return vim.notify("Titan: building titand needs Rust's cargo: https://rustup.rs", vim.log.levels.ERROR)
  end
  if building then
    building[#building + 1] = done
    return
  end
  building = { done }
  -- On Neovim 0.12+ the build is one progress message that says which
  -- crate cargo compiles; older ones get a notice at the start and the end.
  local shown = vim.fn.has("nvim-0.12") == 1
  local id
  local function progress(status, text)
    if shown then
      shown, id = pcall(vim.api.nvim_echo, { { text } }, status ~= "running",
        { kind = "progress", id = id, source = "titan", title = "titand", status = status })
    end
    return shown
  end
  local said_how = ("building (%s); the first build takes a few minutes…"):format(table.concat(how.cmd, " "))
  if not progress("running", said_how) then
    vim.notify("Titan: titand " .. said_how)
  end
  local said, partial = {}, ""
  local function heard(_, data)
    if not data then
      return
    end
    local lines = vim.split(partial .. data, "\n", { plain = true })
    partial = table.remove(lines)
    for _, line in ipairs(lines) do
      said[#said + 1] = line
      local crate = line:match("^%s*Compiling (%S+ v%S+)")
      if crate then
        vim.schedule(function() progress("running", "compiling " .. crate) end)
      end
    end
  end
  vim.system(how.cmd, { cwd = how.cwd, text = true, stderr = heard }, function(r)
    vim.schedule(function()
      local waiting = building
      building = nil
      said[#said + 1] = partial
      if r.code ~= 0 then
        progress("failed", "didn't build")
        local tail = table.concat(vim.list_slice(said, math.max(1, #said - 5)), "\n")
        return vim.notify("Titan: titand didn't build:\n" .. vim.trim(tail), vim.log.levels.ERROR)
      end
      if Config.values.cmd and Config.values.cmd[1] == "titand" then
        Config.values.cmd = Titand.default_cmd()
      end
      local built = State.pipe and "built; :Titan restart starts it" or "built"
      if not progress("success", built) then
        vim.notify("Titan: titand " .. built)
      end
      for _, f in ipairs(waiting) do
        if f then
          f()
        end
      end
    end)
  end)
end

return B
