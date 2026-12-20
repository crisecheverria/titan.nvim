-- What comes from titand unasked: a session finished or needs you, one asks
-- to run a command, a notification was clicked.

local Client = require("titan.client")
local Config = require("titan.config")
local List = require("titan.list")
local own_ui = require("titan.own_ui")

local function on_event(m)
  -- worker_notify: the session says the person should know now.
  if m.event == "notify" then
    return vim.notify(("Titan · %s: %s"):format(m.title or "?", m.text or ""), vim.log.levels.WARN)
  end
  local shown = List.shown_keys()
  if m.event == "turn_ended" and shown[m.session] then
    Client:request({ op = "seen", session = m.session })
  end
  if not Config.values.notify or shown[m.session] then
    return
  end
  if m.event == "waiting" then
    vim.notify(("Titan · %s needs you: %s"):format(m.title or "?", m.text or ""), vim.log.levels.WARN)
  elseif m.event == "turn_ended" then
    vim.notify(("Titan · %s finished (%s)"):format(m.title or "?", m.text or ""))
  end
end

-- A session asks to run a command in a new pane, or to type into one. A
-- setup's own `ask` asks it, else Neovim's own list, never Rex's palette,
-- even when neorex has put it in vim.ui.select: it cuts long lines, so a
-- command could be allowed without its end seen, and a palette that can't
-- open because another is would count as a no.
local asking = {}
local function on_ask(m)
  if asking[m.ask] then
    return
  end
  asking[m.ask] = true
  local choices = {
    { key = "once", label = "Allow once" },
    { key = "pane", label = "Allow in this pane (don't ask again there)" },
    { key = "deny", label = "Deny" },
  }
  vim.schedule(function()
    local prompt = ("Titan · %s"):format(m.text or "?")
    local function done(choice)
      asking[m.ask] = nil
      Client:request({ op = "answer", ask = m.ask, answer = choice and choice.key or "deny" })
    end
    if Config.values.ask ~= Config.default_ask then
      return Config.values.ask(prompt, choices, done)
    end
    own_ui("select")(choices, {
      prompt = prompt,
      format_item = function(c)
        return c.label
      end,
    }, done)
  end)
end

Client.on("event", on_event)
Client.on("ask", on_ask)
-- A notification was clicked: Rex brought this Neovim forward.
Client.on("show", function(m)
  require("titan.sessions").open(m.session)
end)
