local M = {}
local api = vim.api
local icons = require("mini.icons")
local ns = api.nvim_create_namespace("project_grep")

-- Paint the path and line number immediately, leaving fzf's input untouched.
local function decorate_row(buf, row, line)
  -- The reverse layout starts with the prompt, separator and shortcut hint.
  if row < 3 then
    return
  end
  local path_end, number_end = line:find(":%d+:")
  if not path_end then
    return
  end

  -- Skip the pointer and selection marker, which can be multibyte glyphs.
  local offset = vim.fn.byteidx(line, 2)
  local file = line:sub(offset + 1, path_end - 1)
  -- Horizontal scrolling can hide the path. Only infer a type from a recognizable suffix.
  if file == "" or (vim.startswith(file, "··") and not file:match("%.[%w_-]+$")) then
    return
  end
  local icon, hl = icons.get("file", file)
  api.nvim_buf_set_extmark(buf, ns, row, offset, {
    end_col = path_end - 1,
    hl_group = "MiniIconsPurple",
    sign_text = icon,
    sign_hl_group = hl,
  })
  api.nvim_buf_set_extmark(buf, ns, row, path_end, { end_col = number_end - 1, hl_group = "MiniIconsGreen" })

  local code = line:sub(number_end + 1):gsub("│$", ""):gsub("%s+$", "")
  if code ~= "" then
    return { file = file, code = code, offset = number_end }
  end
end

local function decorate_results(win)
  local buf = win.bufnr
  local visible, pending = {}, {}
  local timer = assert(vim.uv.new_timer())

  -- Loading parsers for several languages in one redraw can stall input.
  -- Wait for the list to settle and yield between visible snippets.
  local function highlight_next()
    if timer:is_closing() or timer:is_active() or not api.nvim_buf_is_loaded(buf) then
      return
    end
    local row, item = next(pending)
    if not row then
      return
    end
    pending[row] = nil
    local marks = Snacks.picker.highlight.get_highlights({ file = item.file, code = item.code })
    for _, mark in ipairs(marks[1] or {}) do
      api.nvim_buf_set_extmark(buf, ns, row, item.offset + mark.col, {
        end_col = item.offset + mark.end_col,
        hl_group = mark.hl_group,
        priority = mark.priority,
      })
    end
    vim.schedule(highlight_next)
  end

  local schedule_highlight = vim.schedule_wrap(highlight_next)
  api.nvim_create_autocmd("TermOpen", {
    buffer = buf,
    once = true,
    callback = function()
      vim.wo[win.winid][0].signcolumn = "yes"
    end,
  })
  api.nvim_buf_attach(buf, false, {
    on_lines = function(_, _, _, first, old_last, last)
      if old_last ~= last then
        -- Resizing can move rows or leave marks beyond the new buffer end.
        last = -1
        api.nvim_buf_clear_namespace(buf, ns, first, -1)
        for row in pairs(visible) do
          if row >= first then
            visible[row], pending[row] = nil, nil
          end
        end
      end
      for i, line in ipairs(api.nvim_buf_get_lines(buf, first, last, false)) do
        local row = first + i - 1
        -- Selection changes repaint rows even when the displayed text is identical.
        if visible[row] ~= line then
          api.nvim_buf_clear_namespace(buf, ns, row, row + 1)
          visible[row] = line
          pending[row] = decorate_row(buf, row, line)
        end
      end
      if next(pending) then
        timer:start(150, 0, schedule_highlight)
      end
    end,
    on_detach = function()
      timer:close()
    end,
  })
end

function M.open(dir)
  local cwd = dir or LazyVim.root()
  local args = {
    "--column",
    "--line-number",
    "--no-heading",
    "--smart-case",
    "--max-columns=500",
    "--max-columns-preview",
    "--max-filesize=5M",
  }
  vim.list_extend(args, require("config.picker_ignore").shell_argv(cwd))
  table.insert(args, "-e")
  local flags = table.concat(args, " ")

  require("fzf-lua").grep_project({
    cwd = cwd,
    follow = dir and true,
    hidden = true,
    prompt = "Fuzzy Grep [content]> ",
    rg_opts = "--color=always " .. flags,
    enrich = function(grep)
      -- Only the empty project scan can stream straight from rg to fzf.
      -- Ctrl-G uses a different provider and needs preprocessing for file globs.
      if grep.search == "" and grep.__call_fn == require("fzf-lua.providers.grep").grep then
        grep.rg_opts = "--color=never " .. flags
        grep.fn_transform = nil
        grep.fn_preprocess = nil
        grep.winopts.treesitter = false
        grep.winopts.on_create = decorate_results
        -- Normalize only previewed or selected rows. A leading ~ is a literal filename here.
        grep._fmt = {
          from = function(line)
            return (line:gsub("^~", "./~"):gsub("\r$", ""))
          end,
        }
      end
      return grep
    end,
    fzf_opts = {
      ["--delimiter"] = ":",
      ["--nth"] = "3..",
    },
    actions = {
      ["alt-f"] = false,
    },
    keymap = {
      fzf = {
        ["alt-f"] = [[change-nth(1..|3..)+transform-prompt(if [ "$FZF_NTH" = ".." ]; then printf "Fuzzy Grep [with files]> "; else printf "Fuzzy Grep [content]> "; fi)]],
      },
    },
    winopts = {
      title = " Fuzzy Grep (fzf) ",
      width = 0.95,
      preview = {
        delay = 5,
        layout = "horizontal",
        horizontal = "right:50%",
      },
    },
  })
end

return M
