-- What every part of a feed shares: the feed's table of methods, and where
-- its marks are kept. Each file beside this one adds the methods of its
-- concern to the same table (`function F:winbar`), and feed.lua loads them
-- all and makes feeds.

local F = {}
F.__index = F

-- The blocks' first lines, and the tail the reply arriving is in.
F.ns = vim.api.nvim_create_namespace("titan_feed")

return F
