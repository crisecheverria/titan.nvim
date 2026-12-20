-- Under neorex, where each Neovim window is a Rex pane, a session's pane
-- shows its conversation in mddog (https://mddog.dev) instead of the feed:
-- real heading sizes, tables, diagrams and pictures. The prompt stays a
-- Neovim pane under it.
--
-- This file says when; each concern is a file in view/.

local Config = require("titan.config")
local Reader = require("titan.reader")
local V = require("titan.view.base")

require("titan.view.text")
require("titan.view.place")
require("titan.view.windows")
require("titan.view.handoff")

-- Whether a session's pane shows mddog here: under neorex, with its
-- settings on (and view not "feed"), mddog and Rex there.
function V.on()
  return vim.g.neorex == true and Config.neorex() and Config.values.view ~= "feed" and Reader.exe() ~= nil
    and vim.env.REX_BLOCK ~= nil and V.rex() ~= nil or false
end

return V
