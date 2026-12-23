--!nonstrict
-- The tile in the control center. It is lit while there are updates. A tile can only show symbols of Noctalia, not the
-- logo.

local function render(status)
  local isKnown = type(status) == "table" and not status.missing
  local updates = isKnown and status.updates or 0
  shortcut.setIcon("package")
  shortcut.setLabel(updates > 0 and noctalia.trp("tile.updates", updates) or noctalia.tr("title"))
  shortcut.setActive(updates > 0)
  shortcut.setEnabled(type(status) ~= "table" or not status.missing)
end

noctalia.state.watch("status", render)

function onClick()
  noctalia.runAsync("nix-manager panel")
end

function onRightClick()
  noctalia.runAsync("nix-manager panel updates")
end

render(noctalia.state.get("status"))
