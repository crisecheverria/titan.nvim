-- A session's whole conversation, as Markdown.

local Client = require("titan.client")
local Mddog = require("titan.mddog")

local C = {}

-- The whole conversation of session `key`, as Markdown, to `done(text)`.
-- With its pictures as images: attached, handed back by a tool, or a path
-- typed in a message.
function C.whole(key, done)
  Client:request({ op = "export", session = key, pictures = true }, function(m)
    if m.type ~= "export" then
      return vim.notify("Titan: " .. (m.error or "couldn't export"), vim.log.levels.ERROR)
    end
    done(Mddog.typed_pictures(m.text))
  end)
end

return C
