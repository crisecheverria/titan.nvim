-- Rex's command as the mddog view uses it, for check.lua: answers `block ls`,
-- `split` and `block close` for this Neovim's windows as neorex's panes, and
-- keeps each call in `calls`.
return function(calls)
  local made, asked = {}, {}
  return function(argv)
    calls[#calls + 1] = argv
    local cmd = table.concat(argv, " ", 2)
    if cmd:find("^block ls") then
      local list = { { block_id = "block:me", window_id = "w1", label = "me" } }
      local seen = {}
      for _, w in ipairs(vim.api.nvim_list_wins()) do
        local tail = vim.api.nvim_buf_get_name(vim.api.nvim_win_get_buf(w)):match("^titan://[^/]+/(.*)$")
        -- A second window on the same buffer (:vsplit) is a pane of its
        -- own, which neorex makes a moment after the window: listed from
        -- the second time it's asked for.
        if tail and not seen[tail] then
          seen[tail] = true
          list[#list + 1] = { block_id = "block:" .. tail, window_id = "w1", label = tail }
        else
          asked[w] = (asked[w] or 0) + 1
          if asked[w] > 1 then list[#list + 1] = { block_id = "block:win" .. w, window_id = "w1", label = tail or "win" } end
        end
      end
      for b in pairs(made) do list[#list + 1] = { block_id = b, window_id = "w1", label = "mdd" } end
      return vim.json.encode({ blocks = list })
    elseif cmd:find("^split") then
      local b = "block:mdd" .. (#vim.tbl_keys(made) + 1)
      made[b] = true
      return vim.json.encode({ block_ids = { b } })
    elseif cmd:find("^block close") then
      made[argv[4]] = nil
      return ""
    end
    return ""
  end
end
