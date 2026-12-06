.pragma library
function count(value) { return typeof value === "number" && isFinite(value) ? Math.max(0, Math.min(999999, Math.floor(value))) : 0 }
function read(value) {
  var source = value && typeof value === "object" && !Array.isArray(value) ? value : ({})
  var counts = source.counts && typeof source.counts === "object" ? source.counts : ({})
  return { updatedAt: (typeof source.updatedAt === "number" && isFinite(source.updatedAt) && source.updatedAt <= Date.now() + 60000 ? Math.max(0, source.updatedAt) : 0),
    running: source.running === true, connected: source.connected === true, panelOpen: source.panelOpen === true, partial: source.partial === true,
    counts: { working: count(counts.working), waiting: count(counts.waiting), done: count(counts.done), failed: count(counts.failed) } }
}
