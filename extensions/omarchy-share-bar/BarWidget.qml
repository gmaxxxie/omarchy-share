// Omarchy Share — status bar entry.
//
// Left click: open the management app (omarchy-share-gui).
// Right click: run `omarchy-share doctor` in a terminal.
//
// The widget polls `omarchy-share status` every pollSeconds seconds:
//   - dimmed / gray: daemon is offline (click to start it from the app)
//   - normal: daemon up, engine running (sharing)
//   - active (urgent tint): daemon up but the engine is down
import QtQuick
import Quickshell
import Quickshell.Io
import qs.Ui

BarWidget {
  id: root
  moduleName: "io.omarchy.share"

  property bool daemonUp: false
  property bool engineUp: false
  property string roleText: ""
  property string statusLine: "omarchy-share: not checked"
  property real pollSeconds: 4

  readonly property bool opened: false

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: "\uf11c" // fa-keyboard, same icon font as the rest of the bar
    horizontalMargin: 7.5
    dimmed: !root.daemonUp
    active: root.daemonUp && !root.engineUp
    onPressed: function(button) {
      if (!root.bar) return
      if (button === Qt.RightButton) root.bar.run("omarchy-share doctor")
      else root.bar.run("omarchy-share-gui")
    }
  }

  Timer {
    id: pollTimer
    interval: root.pollSeconds * 1000
    running: true
    repeat: true
    triggeredOnStart: true
    onTriggered: {
      if (!statusProc.running) statusProc.running = true
    }
  }

  Process {
    id: statusProc
    running: false
    command: ["omarchy-share", "status"]

    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: root.applyStatus(text)
    }
  }

  function applyStatus(output) {
    var out = String(output || "")
    root.daemonUp = out.indexOf("Status: running") >= 0
    var roleMatch = out.match(/Role: (\S+)/)
    root.roleText = roleMatch ? roleMatch[1] : ""
    var engineMatch = out.match(/Engine: (\S+)/)
    root.engineUp = engineMatch ? engineMatch[1] === "running" : false
    if (!root.daemonUp) {
      root.statusLine = "omarchy-share: daemon offline — click to manage/start"
    } else if (root.engineUp) {
      root.statusLine = "omarchy-share: " + root.roleText + " · sharing"
    } else {
      root.statusLine = "omarchy-share: " + root.roleText + " · engine down"
    }
  }
}