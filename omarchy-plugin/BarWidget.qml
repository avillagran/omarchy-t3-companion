import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Status.js" as Status
import "UpdateStatus.js" as UpdateStatus

BarWidget {
  id: root
  moduleName: "io.github.avillagran.omarchy-t3-companion"
  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }
  property var status: ({})
  property var update: UpdateStatus.read({})
  property var serverMode: ({})
  property real now: Date.now()
  readonly property bool live: status.running === true && status.connected === true && now - (status.updatedAt || 0) < 60000
  readonly property var counts: live ? status.counts : ({working:0, waiting:0, done:0, failed:0})
  readonly property bool opened: live && status.panelOpen === true
  readonly property bool updateAttention: live && (update.pendingRestart || update.problems.length > 0 || update.error.length > 0)
  readonly property string launcher: Qt.resolvedUrl("bin/t3-companion-plugin").toString().replace(/^file:\/\//, "")
  FileView {
    id: statusFile
    path: Quickshell.env("HOME") + "/.local/state/t3-companion-live/bar-status.json"
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: { try { var raw = JSON.parse(text()); root.status = Status.read(raw); root.update = UpdateStatus.read(raw.update); root.serverMode = (raw.serverMode && typeof raw.serverMode === "object") ? raw.serverMode : ({}) } catch (e) { root.status = Status.read({}); root.update = UpdateStatus.read({}) }; root.now = Date.now() }
    onLoadFailed: { root.status = Status.read({}); root.update = UpdateStatus.read({}) }
  }
  property var dock: ({})
  readonly property bool panelMode: dock.mode === "panel"
  FileView {
    id: dockFile
    path: Quickshell.env("HOME") + "/.local/state/t3-companion-live/dock.json"
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: { try { var raw = JSON.parse(text()); root.dock = raw && typeof raw === "object" ? raw : {} } catch (e) { root.dock = {} } }
    onLoadFailed: root.dock = {}
  }
  Timer { interval: 15000; repeat: true; running: true; onTriggered: { root.now = Date.now(); statusFile.reload() } }
  Process { command: [root.launcher,"start"]; running: true }
  property var queued: []
  Process { id: action; onExited: if (root.queued.length) { var next=root.queued[0]; root.queued=root.queued.slice(1); root.run(next) } }
  function anchor() {
    var w = button.QsWindow.window
    if (!w || !w.contentItem) return ""
    var p = button.mapToItem(w.contentItem, 0, 0)
    var position = root.bar && root.bar.position ? root.bar.position : "top"
    var vertical = position === "left" || position === "right"
    var full = vertical ? w.width : w.height
    var strip = w.exclusionMode === ExclusionMode.Normal && w.exclusiveZone > 0 ? Math.min(full, w.exclusiveZone) : full
    return JSON.stringify({screen: w.screen ? w.screen.name : "", position: position,
      barSize: root.barSize || Style.bar.statusSlot,
      x: position === "right" ? p.x - (full - strip) : p.x,
      y: position === "bottom" ? p.y - (full - strip) : p.y,
      width: button.width, height: button.height})
  }
  function run(command) {
    if(action.running) { root.queued=root.queued.concat([command]); return }
    var args = [root.launcher,command]
    if (command === "open" || command === "toggle" || command === "app" || command === "panel") { var a = anchor(); if (a) args.push(a) }
    action.command=args; action.running=true
  }
  function open() { run("open") }
  function close() { run("close") }
  function togglePanel() { run("toggle") }
  function pillAt(x,y) { var p=button.mapToItem(row,x,y); return root.vertical ? y >= Style.space(24) : p.x >= Style.space(24) }
  function pillWidthFor(n) { return Style.space(n>99 ? 23 : n>9 ? 18 : 14) }
  function pillText(n) { return n>99 ? "99+" : Commons.I18n.formatNumber(n) }
  property var themeColors: ({})
  FileView {
    id: themeFile
    path: Color.currentThemePath + "/colors.toml"
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: {
      var colors={}
      String(text()).split("\n").forEach(function(line){ var match=line.match(/^\s*([a-zA-Z0-9_]+)\s*=\s*["'](#[0-9a-fA-F]{6})["']/); if(match)colors[match[1]]=match[2] })
      root.themeColors=colors
    }
  }
  function themed(name,fallback) { return themeColors[name] || fallback }
  readonly property bool working: counts.working > 0
  readonly property string tone: counts.failed>0 ? "failed" : counts.waiting>0 ? "waiting" : working ? "working" : "idle"
  readonly property color toneColor: tone==="failed" ? Color.urgent : tone==="waiting" ? themed("yellow",Color.accent) : themed("blue",Color.accent)
  property real spin: 0.4
  // Display-rate animation recomposes the whole bar; O3 limits motion to eight steps per second.
  Timer {
    interval: 125
    repeat: true
    running: root.live && root.working && root.visible && !root.vertical && Style.duration(125) > 0
    onTriggered: root.spin = (root.spin + 0.125) % 3600
    onRunningChanged: if (!running) root.spin = 0.4
  }
  readonly property var badges: [{key:"working",tint:Color.accent},{key:"waiting",tint:Color.accent},{key:"done",tint:Color.accent},{key:"failed",tint:Color.urgent}].filter(function(b){return root.counts[b.key]>0})
  readonly property string tooltip: {
    if (!live) return strings.t("offline")
    var parts=[strings.t("title")]
    ;["working","waiting","done","failed"].forEach(function(key){ parts.push(strings.tn("count."+key,root.counts[key]).arg(Commons.I18n.formatNumber(root.counts[key]))) })
    if (status.partial) parts.push(strings.t("partial"))
    var lines=[parts.join(" · ")]
    var u=root.update
    if (u.installed) lines.push(strings.t("update.version").arg(u.installed.replace(/^v/,"")).arg(u.patchesOk).arg(u.patchesTotal))
    if (u.problems.length) lines.push(strings.t("update.problems").arg(u.problems.join(", ")))
    if (u.pendingRestart) lines.push(strings.t("update.pending"))
    if (u.busy) lines.push(strings.t("update.busy."+u.busy))
    if (u.error) lines.push(strings.t("update.error").arg(u.error))
    if (root.serverMode.error) lines.push(strings.t("server.error").arg(root.serverMode.error))
    return lines.join("\n")
  }
  readonly property real contentWidth: row.implicitWidth + Style.space(6)
  implicitWidth: root.vertical ? Style.bar.statusSlot : Math.max(Style.bar.statusSlot,contentWidth)
  implicitHeight: root.vertical ? Math.max(Style.bar.statusSlot,column.implicitHeight+Style.space(8)) : Style.bar.statusSlot
  BarIconButton {
    id: button
    objectName: "t3CompanionButton"
    anchors.fill: parent
    bar: root.bar
    active: root.opened || (root.panelMode && root.dock.opened === true)
    slotSize: root.vertical ? root.implicitHeight : root.implicitWidth
    tooltipText: root.tooltip
    iconComponent: Component { Item {} }
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.LeftButton) { menu.open=false; if(root.pillAt(pointer.point.position.x,pointer.point.position.y))root.togglePanel();else root.run("app") }
      else if(mouseButton === Qt.MiddleButton)root.togglePanel()
      else if(mouseButton === Qt.RightButton)menu.open=!menu.open
    }

    HoverHandler { id: pointer }

    Item {
      id: row
      visible: !root.vertical
      anchors.centerIn: parent
      readonly property int widest: Math.max(root.counts.working || 0, root.counts.done || 0)
      readonly property real pillWidth: root.pillWidthFor(widest)
      implicitWidth: Style.space(25) + pillWidth + (waitingPill.visible ? Style.space(3) + waitingPill.width : 0)
      implicitHeight: Style.bar.statusSlot
      width: implicitWidth; height: implicitHeight

      Item {
        id: indicator
        width: Style.space(24); height: width
        anchors.verticalCenter: parent.verticalCenter
        Text {
          anchors.centerIn: parent
          textFormat: Text.PlainText
          text: "T3"
          font.family: Style.fontFamily
          font.pixelSize: Style.space(11)
          font.bold: true
          color: root.live ? Color.accent : Color.muted
        }
        Rectangle {
          objectName: "t3CompanionUpdateDot"
          visible: root.updateAttention
          width: Style.space(4); height: width; radius: width / 2
          x: indicator.width - width - Style.space(2); y: Style.space(3)
          color: root.update.error || root.update.problems.length ? Color.urgent : root.themed("green", Color.accent)
        }
        Repeater {
          model: root.tone !== "idle" ? 3 : 0
          Rectangle {
            required property int index
            readonly property real angle: root.working ? root.spin * 2 * Math.PI / 1.6 - index * 0.5 : -Math.PI / 4
            width: Style.space([3.4, 2.6, 2][index]); height: width; radius: width / 2
            color: root.toneColor
            opacity: root.working ? [1, 0.55, 0.25][index] : index ? 0 : 1
            x: indicator.width / 2 + Style.space(11) * Math.cos(angle) - width / 2
            y: indicator.height / 2 + Style.space(10) * Math.sin(angle) - height / 2
          }
        }
      }
      Repeater {
        model: [
          { key: "working", tint: root.themed("blue", Color.accent), top: true },
          { key: "done", tint: root.themed("green", Color.accent), top: false }
        ]
        Rectangle {
          required property var modelData
          readonly property real inset: Math.max(0, (row.height - Style.space(23)) / 2)
          objectName: "t3CompanionBadge_" + modelData.key
          x: Style.space(25)
          y: modelData.top ? inset : row.height - inset - height
          width: row.pillWidth; height: Style.space(10); radius: Style.space(2.5)
          color: modelData.tint
          opacity: root.live ? 1 : 0.4
          Text {
            anchors.centerIn: parent
            textFormat: Text.PlainText
            text: root.pillText(root.counts[modelData.key] || 0)
            font.pixelSize: Style.space(8)
            font.bold: true
            color: Color.popups.background
          }
        }
      }
      Rectangle {
        id: waitingPill
        objectName: "t3CompanionBadge_waiting"
        visible: (root.counts.waiting || 0) > 0
        x: Style.space(28) + row.pillWidth
        anchors.verticalCenter: parent.verticalCenter
        width: root.pillWidthFor(root.counts.waiting || 0); height: Style.space(10); radius: Style.space(2.5)
        color: root.themed("yellow", Color.accent)
        Text {
          anchors.centerIn: parent
          textFormat: Text.PlainText
          text: root.pillText(root.counts.waiting || 0)
          font.pixelSize: Style.space(8)
          font.bold: true
          color: Color.popups.background
        }
      }
    }

    Column {
      id: column
      visible: root.vertical
      anchors.centerIn: parent
      spacing: Style.space(2)
      Text {
        anchors.horizontalCenter: parent.horizontalCenter
        textFormat: Text.PlainText
        text: "T3"
        font.family: Style.fontFamily
        font.pixelSize: Style.font.caption
        font.bold: true
        color: root.bar ? root.bar.foreground : Color.bar.text
        opacity: root.live ? 1 : 0.5
      }
      Repeater {
        model: root.badges
        delegate: Rectangle {
          required property var modelData
          anchors.horizontalCenter: parent.horizontalCenter
          width: Style.space(6); height: width; radius: width / 2
          color: modelData.tint
        }
      }
    }
  }

  PopupCard {
    id: menu
    objectName: "t3CompanionMenu"
    anchorItem: button
    bar: root.bar
    contentWidth: menu.fittedContentWidth(Style.space(230))
    contentHeight: menu.fittedContentHeight(entries.implicitHeight)
    Column {
      id: entries
      anchors.fill: parent
      Repeater {
        model: {
          var items=[{key:root.opened?"hide":"show",action:"toggle"}]
          if (root.panelMode) items.push({key:root.dock.opened===true?"panel.hide":"panel.show",action:"panel"},{key:"panel.release",action:"panel-release"})
          else items.push({key:"app",action:"app"},{key:"panel.enter",action:"panel"})
          items.push({key:"refresh",action:"refresh"})
          if (root.update.pendingRestart) items.push({key:"update.restart",action:"update-restart"})
          items.push({key:"update.check",action:"update-check"})
          if (root.update.problems.length) items.push({key:"update.retry",action:"update-retry"})
          if (root.update.hasPrevious) items.push({key:"update.rollback",action:"update-rollback"})
          var server=root.serverMode
          if (!server.busy && server.enabled === true) items.push({key:"server.disable",action:"server-disable"})
          else if (!server.busy && server.available === true && server.external !== true) items.push({key:"server.enable",action:"server-enable"})
          return items
        }
        delegate: Item {
          required property var modelData
          width: entries.width
          height: Style.space(30)
          Text { anchors.fill: parent; anchors.leftMargin: Style.space(10); verticalAlignment: Text.AlignVCenter; textFormat: Text.PlainText; text: strings.t(modelData.key); color: Color.popups.text; font.pixelSize: Style.font.body }
          TapHandler { onTapped: { menu.open=false; root.run(modelData.action) } }
        }
      }
    }
  }
}
