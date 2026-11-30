local picker = {}

function picker.show_pdf()
    hl.exec_cmd("file-picker --window --pdf")
end

function picker.show_recent()
    hl.exec_cmd("file-picker --window --recent")
end

return picker
