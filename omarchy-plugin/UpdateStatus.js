.pragma library
function count(value) { return typeof value === "number" && isFinite(value) ? Math.max(0, Math.min(999, Math.floor(value))) : 0 }
function text(value) { return typeof value === "string" ? value.slice(0, 160) : "" }
function read(value) {
  var u = value && typeof value === "object" && !Array.isArray(value) ? value : ({})
  var problems = Array.isArray(u.problems) ? u.problems.slice(0, 20).map(function(p){ return text(p && p.name) }).filter(function(n){ return n.length > 0 }) : []
  return { installed: text(u.installed), latest: text(u.latest), pendingRestart: u.pendingRestart === true, hasPrevious: u.hasPrevious === true,
    patchesOk: count(u.patchesOk), patchesTotal: count(u.patchesTotal), problems: problems, busy: text(u.busy), error: text(u.error) }
}
