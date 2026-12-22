-- What this Neovim knows of titand: plain data, which client.lua keeps up
-- to date and everything else reads. `require("titan")._state()` gives it,
-- for tests and scripts.

return {
  pipe = nil, -- the socket, once connected
  connecting = false,
  restarting = false, -- :Titan restart: titand is to go and come back
  sessions = {}, -- the last list titand sent
  spaces = {}, -- the last Spaces list titand sent
  notes_new = {}, -- a Space's id -> true: its session changed its note since you looked
  feeds = {}, -- key -> Feed, for the sessions opened here
  waiting = {}, -- req -> callback
  next_req = 0,
  outbox = {}, -- lines to send once connected
}
