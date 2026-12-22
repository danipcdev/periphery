import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// Omarchy top-bar widget + popup card for Periphery (Bluetooth & 2.4 GHz batteries).
Panel {
  id: root
  moduleName: "dani.periphery"
  ipcTarget: "dani.periphery"
  manageIpc: false

  readonly property bool vertical: bar ? bar.vertical : false
  readonly property int barSize: bar ? bar.barSize : Style.bar.sizeHorizontal
  readonly property color fg: bar ? bar.barForeground : Commons.Color.foreground
  readonly property color bg: bar ? bar.background : Commons.Color.background
  readonly property color fgPopup: Commons.Color.popups.text
  readonly property color bgPopup: Commons.Color.popups.background
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family

  property var devices: []
  property int activeCount: 0
  property int totalCount: 0
  property int lowestBattery: -1
  property bool hasLowBattery: false
  property bool loading: true
  property string busyDeviceId: ""
  property string errorText: ""

  readonly property string peripheryBin:
    "command -v periphery || printf '%s/.local/bin/periphery' \"$HOME\""

  function batteryColor(pct) {
    if (pct < 0) return Qt.alpha(root.fgPopup, 0.45)
    if (pct <= 20) return Commons.Color.urgent
    if (pct < 50) return "#e0af68"
    return "#9ece6a"
  }

  function refresh() {
    if (fetchProc.running) return
    fetchProc.buffer = ""
    fetchProc.running = true
  }

  function toggleBluetooth(dev) {
    if (!dev || !dev.bluetoothObjectPath || actionProc.running) return
    root.busyDeviceId = dev.id
    root.errorText = ""
    var flag = dev.connected ? "--disconnect" : "--connect"
    actionProc.command = [
      "sh", "-c",
      "exec \"$(" + root.peripheryBin + ")\" " + flag + " \"$1\"",
      "_",
      dev.bluetoothObjectPath
    ]
    actionProc.running = true
  }

  function openFullApp() {
    root.close()
    Quickshell.execDetached([
      "sh", "-c",
      "exec \"$(" + root.peripheryBin + ")\""
    ])
  }

  onOpenedChanged: {
    if (opened) {
      root.errorText = ""
      root.refresh()
    }
  }

  Component.onCompleted: root.refresh()

  // Gentle background refresh so the bar indicator stays fresh without draining mice.
  Timer {
    interval: 60000
    running: true
    repeat: true
    onTriggered: root.refresh()
  }

  Process {
    id: fetchProc
    property string buffer: ""
    command: ["sh", "-c", "exec \"$(" + root.peripheryBin + ")\" --json"]
    stdout: SplitParser {
      onRead: function(line) { fetchProc.buffer += line }
    }
    onExited: function(code) {
      root.loading = false
      if (code !== 0 || fetchProc.buffer.trim() === "") {
        root.errorText = "Could not query periphery (--json)"
        return
      }
      try {
        var data = JSON.parse(fetchProc.buffer)
        var all = data.devices || []
        // Keep the top-bar popup focused: hide disconnected wired USB history (shown in full GPUI app).
        var visible = []
        for (var i = 0; i < all.length; i++) {
          if (all[i].isWired && !all[i].connected) continue
          visible.push(all[i])
        }
        root.devices = visible
        root.activeCount = data.activeCount || 0
        root.totalCount = visible.length
        root.lowestBattery = (data.lowestBattery === null || data.lowestBattery === undefined)
          ? -1 : data.lowestBattery
        root.hasLowBattery = !!data.hasLowBattery
        root.errorText = ""
      } catch (e) {
        root.errorText = "Invalid JSON from periphery"
      }
    }
  }

  Process {
    id: actionProc
    onExited: function(code) {
      root.busyDeviceId = ""
      if (code !== 0) {
        root.errorText = "Bluetooth action failed (device may be out of range)"
      }
      root.refresh()
    }
  }

  // ------------------------------------------------------------ bar button

  implicitWidth: vertical ? barSize : barPill.implicitWidth + Style.space(6)
  implicitHeight: vertical ? barPill.implicitHeight + Style.space(6) : barSize

  Rectangle {
    id: barPill
    anchors.centerIn: parent
    implicitWidth: barRow.implicitWidth + Style.space(10)
    implicitHeight: Math.min(root.barSize - Style.space(6), Style.space(26))
    radius: Style.cornerRadius
    color: root.opened
      ? Style.selectedAccentFill(root.fg, root.bg)
      : (barMouse.containsMouse ? Style.hoverFillFor(root.fg, root.bg) : "transparent")

    Row {
      id: barRow
      anchors.centerIn: parent
      spacing: Style.space(5)

      // Crisp vector battery silhouette (font-independent, shows lowest active level)
      Item {
        width: Style.space(18)
        height: Style.space(11)
        anchors.verticalCenter: parent.verticalCenter

        Rectangle {
          id: batBody
          anchors.left: parent.left
          anchors.verticalCenter: parent.verticalCenter
          width: Style.space(15)
          height: Style.space(10)
          radius: Style.space(2)
          color: "transparent"
          border.width: 1.5
          border.color: root.hasLowBattery ? Commons.Color.urgent : root.fg

          Rectangle {
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            anchors.margins: 2
            radius: 1
            width: {
              var innerMax = Math.max(0, batBody.width - 4)
              if (root.lowestBattery < 0) return innerMax * 0.5
              return Math.max(2, Math.round(innerMax * Math.min(100, root.lowestBattery) / 100))
            }
            color: root.hasLowBattery ? Commons.Color.urgent : root.fg
            opacity: root.lowestBattery < 0 ? 0.45 : 0.95
          }
        }

        // Battery positive terminal nub
        Rectangle {
          anchors.left: batBody.right
          anchors.leftMargin: 1
          anchors.verticalCenter: parent.verticalCenter
          width: Style.space(2)
          height: Style.space(4)
          radius: 1
          color: root.hasLowBattery ? Commons.Color.urgent : root.fg
        }
      }

      Text {
        visible: root.hasLowBattery && root.lowestBattery >= 0 && !root.vertical
        anchors.verticalCenter: parent.verticalCenter
        text: root.lowestBattery + "%"
        color: Commons.Color.urgent
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        font.bold: true
      }
    }

    MouseArea {
      id: barMouse
      anchors.fill: parent
      hoverEnabled: true
      acceptedButtons: Qt.LeftButton | Qt.RightButton
      cursorShape: Qt.PointingHandCursor
      onClicked: function(mouse) {
        if (mouse.button === Qt.RightButton) root.openFullApp()
        else root.toggle()
      }
    }
  }

  // ------------------------------------------------------------ popup card

  KeyboardPanel {
    id: panel
    anchorItem: root
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: popupRoot
    contentWidth: panel.fittedContentWidth(Style.space(380))
    contentHeight: panel.fittedContentHeight(
      Math.min(Style.space(520), Math.max(Style.space(180), popupColumn.implicitHeight + Style.space(24)))
    )

    FocusScope {
      id: popupRoot
      anchors.fill: parent
      focus: true

      Keys.onEscapePressed: root.close()
      Keys.onPressed: function(ev) {
        if (ev.key === Qt.Key_R) {
          root.refresh()
          ev.accepted = true
        }
      }

      Column {
        id: popupColumn
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Style.space(12)
        spacing: Style.space(10)

        // Header
        Item {
          width: parent.width
          height: headerLeft.implicitHeight

          Column {
            id: headerLeft
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.space(2)

            Row {
              spacing: Style.space(6)
              Rectangle {
                width: Style.space(7)
                height: Style.space(7)
                radius: width / 2
                anchors.verticalCenter: parent.verticalCenter
                color: Commons.Color.accent
              }
              Text {
                text: "Periphery"
                color: root.fgPopup
                font.family: root.fontFamily
                font.pixelSize: Style.font.subtitle
                font.bold: true
              }
            }

            Text {
              text: root.loading
                ? "Scanning wireless peripherals..."
                : (root.activeCount + " active · " + root.totalCount + " total")
              color: root.fgPopup
              opacity: 0.65
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }
          }

          Row {
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.space(6)

            // Refresh button
            Rectangle {
              width: refreshLbl.implicitWidth + Style.space(14)
              height: Style.space(26)
              radius: Style.cornerRadius
              color: refreshMouse.containsMouse
                ? Style.hoverFillFor(root.fgPopup, root.bgPopup)
                : Style.normalFillFor(root.fgPopup, root.bgPopup)
              border.width: 1
              border.color: Qt.alpha(root.fgPopup, 0.14)

              Text {
                id: refreshLbl
                anchors.centerIn: parent
                text: fetchProc.running ? "..." : "Refresh"
                color: root.fgPopup
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }

              MouseArea {
                id: refreshMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.refresh()
              }
            }

            // Open full GPUI window button
            Rectangle {
              width: openLbl.implicitWidth + Style.space(14)
              height: Style.space(26)
              radius: Style.cornerRadius
              color: openMouse.containsMouse
                ? Qt.alpha(Commons.Color.accent, 0.25)
                : Qt.alpha(Commons.Color.accent, 0.14)
              border.width: 1
              border.color: Qt.alpha(Commons.Color.accent, 0.45)

              Text {
                id: openLbl
                anchors.centerIn: parent
                text: "Open"
                color: root.fgPopup
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
                font.bold: true
              }

              MouseArea {
                id: openMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.openFullApp()
              }
            }
          }
        }

        // Error banner (optional)
        Rectangle {
          visible: root.errorText !== ""
          width: parent.width
          height: errLbl.implicitHeight + Style.space(12)
          radius: Style.cornerRadius
          color: Qt.alpha(Commons.Color.urgent, 0.16)
          border.width: 1
          border.color: Commons.Color.urgent

          Text {
            id: errLbl
            anchors.fill: parent
            anchors.margins: Style.space(6)
            text: root.errorText
            color: root.fgPopup
            wrapMode: Text.WordWrap
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
          }
        }

        // Divider
        Rectangle {
          width: parent.width
          height: 1
          color: Qt.alpha(root.fgPopup, 0.12)
        }

        // Empty state
        Text {
          visible: !root.loading && root.devices.length === 0
          width: parent.width
          horizontalAlignment: Text.AlignHCenter
          padding: Style.space(16)
          text: "No wireless peripherals detected"
          color: root.fgPopup
          opacity: 0.65
          font.family: root.fontFamily
          font.pixelSize: Style.font.bodySmall
        }

        // Scrollable device cards
        Flickable {
          id: deviceScroll
          visible: root.devices.length > 0
          width: parent.width
          height: Math.min(Style.space(390), deviceListCol.implicitHeight)
          contentWidth: width
          contentHeight: deviceListCol.implicitHeight
          clip: true
          boundsBehavior: Flickable.StopAtBounds

          Column {
            id: deviceListCol
            width: deviceScroll.width
            spacing: Style.space(8)

            Repeater {
              model: root.devices

              delegate: Rectangle {
                id: card
                required property var modelData
                readonly property var dev: modelData
                readonly property bool isBusy: root.busyDeviceId === dev.id

                width: deviceListCol.width
                height: cardRow.implicitHeight + Style.space(18)
                radius: Style.cornerRadius
                color: Style.normalFillFor(root.fgPopup, root.bgPopup)
                border.width: 1
                border.color: Qt.alpha(root.fgPopup, 0.12)

                Row {
                  id: cardRow
                  anchors.left: parent.left
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  anchors.leftMargin: Style.space(10)
                  anchors.rightMargin: Style.space(10)
                  spacing: Style.space(10)

                  // Category badge
                  Rectangle {
                    width: Style.space(30)
                    height: Style.space(30)
                    radius: Style.cornerRadius
                    anchors.verticalCenter: parent.verticalCenter
                    color: Qt.alpha(root.fgPopup, 0.06)
                    border.width: 1
                    border.color: Qt.alpha(root.fgPopup, 0.10)

                    Text {
                      anchors.centerIn: parent
                      text: card.dev.glyph || "⚡"
                      font.pixelSize: Style.font.body
                    }
                  }

                  // Left info column
                  Column {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.max(Style.space(100), cardRow.width - Style.space(30) - rightCol.implicitWidth - Style.space(20))
                    spacing: Style.space(3)

                    Text {
                      width: parent.width
                      text: card.dev.name || ""
                      elide: Text.ElideRight
                      color: root.fgPopup
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.bodySmall
                      font.bold: true
                    }

                    Row {
                      spacing: Style.space(6)

                      Text {
                        text: card.dev.transport || ""
                        color: root.fgPopup
                        opacity: 0.65
                        font.family: root.fontFamily
                        font.pixelSize: Style.font.caption
                      }

                      Rectangle {
                        width: Style.space(5)
                        height: Style.space(5)
                        radius: width / 2
                        anchors.verticalCenter: parent.verticalCenter
                        color: card.dev.connected ? "#9ece6a" : Qt.alpha(root.fgPopup, 0.35)
                      }

                      Text {
                        text: card.dev.connected ? "Connected" : "Standby"
                        color: root.fgPopup
                        opacity: 0.65
                        font.family: root.fontFamily
                        font.pixelSize: Style.font.caption
                      }
                    }
                  }

                  // Right telemetry + Bluetooth toggle column
                  Column {
                    id: rightCol
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Style.space(5)

                    // Split L / R / Case pills
                    Row {
                      visible: card.dev.batteryKind === "split"
                      anchors.right: parent.right
                      spacing: Style.space(4)

                      Repeater {
                        model: {
                          var items = []
                          if (card.dev.left !== null && card.dev.left !== undefined)
                            items.push({ label: "L", pct: card.dev.left })
                          if (card.dev.right !== null && card.dev.right !== undefined)
                            items.push({ label: "R", pct: card.dev.right })
                          if (card.dev.case !== null && card.dev.case !== undefined)
                            items.push({ label: "Case", pct: card.dev.case })
                          return items
                        }

                        delegate: Rectangle {
                          required property var modelData
                          width: cellRow.implicitWidth + Style.space(8)
                          height: Style.space(20)
                          radius: Style.space(4)
                          color: Qt.alpha(root.fgPopup, 0.07)
                          border.width: 1
                          border.color: Qt.alpha(root.fgPopup, 0.12)

                          Row {
                            id: cellRow
                            anchors.centerIn: parent
                            spacing: Style.space(3)

                            Rectangle {
                              width: Style.space(5)
                              height: Style.space(5)
                              radius: width / 2
                              anchors.verticalCenter: parent.verticalCenter
                              color: root.batteryColor(modelData.pct)
                            }
                            Text {
                              text: modelData.label + " " + modelData.pct + "%"
                              color: root.fgPopup
                              font.family: root.fontFamily
                              font.pixelSize: Style.font.caption
                            }
                          }
                        }
                      }

                      Text {
                        visible: !!card.dev.charging
                        anchors.verticalCenter: parent.verticalCenter
                        text: "⚡"
                        color: Commons.Color.accent
                        font.pixelSize: Style.font.caption
                      }
                    }

                    // Single percentage bar + text
                    Row {
                      visible: card.dev.batteryKind === "single"
                      anchors.right: parent.right
                      spacing: Style.space(6)

                      Rectangle {
                        width: Style.space(44)
                        height: Style.space(6)
                        radius: Style.space(3)
                        anchors.verticalCenter: parent.verticalCenter
                        color: Qt.alpha(root.fgPopup, 0.16)

                        Rectangle {
                          anchors.left: parent.left
                          anchors.top: parent.top
                          anchors.bottom: parent.bottom
                          radius: Style.space(3)
                          width: {
                            var p = (card.dev.percentage !== null && card.dev.percentage !== undefined)
                              ? Math.min(100, Math.max(0, card.dev.percentage)) : 0
                            return p > 0 ? Math.max(4, Math.round(parent.width * p / 100)) : 0
                          }
                          color: root.batteryColor(
                            (card.dev.percentage !== null && card.dev.percentage !== undefined)
                              ? card.dev.percentage : -1
                          )
                        }
                      }

                      Text {
                        text: (card.dev.charging ? "⚡ " : "") + (card.dev.percentage !== null ? card.dev.percentage + "%" : "--")
                        color: root.fgPopup
                        font.family: root.fontFamily
                        font.pixelSize: Style.font.bodySmall
                        font.bold: true
                      }
                    }

                    // Wired USB badge
                    Rectangle {
                      visible: card.dev.batteryKind === "wired"
                      anchors.right: parent.right
                      width: wiredLbl.implicitWidth + Style.space(10)
                      height: Style.space(20)
                      radius: Style.space(4)
                      color: Qt.alpha(root.fgPopup, 0.07)
                      border.width: 1
                      border.color: Qt.alpha(root.fgPopup, 0.12)

                      Text {
                        id: wiredLbl
                        anchors.centerIn: parent
                        text: "Wired"
                        color: root.fgPopup
                        opacity: 0.75
                        font.family: root.fontFamily
                        font.pixelSize: Style.font.caption
                      }
                    }

                    // Unavailable telemetry label
                    Text {
                      visible: card.dev.batteryKind === "unavailable"
                      anchors.right: parent.right
                      text: card.dev.summary || "No telemetry"
                      color: root.fgPopup
                      opacity: 0.55
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.caption
                    }

                    // Bluetooth Connect / Disconnect button
                    Rectangle {
                      visible: !!card.dev.supportsBluetoothToggle
                      anchors.right: parent.right
                      width: btBtnText.implicitWidth + Style.space(14)
                      height: Style.space(22)
                      radius: Style.space(4)
                      color: card.isBusy
                        ? Qt.alpha(root.fgPopup, 0.08)
                        : (!card.dev.connected
                          ? (btMouse.containsMouse ? Qt.alpha(Commons.Color.accent, 0.85) : Commons.Color.accent)
                          : (btMouse.containsMouse ? Style.hoverFillFor(root.fgPopup, root.bgPopup) : Qt.alpha(root.fgPopup, 0.08)))
                      border.width: 1
                      border.color: !card.dev.connected && !card.isBusy
                        ? Commons.Color.accent
                        : Qt.alpha(root.fgPopup, 0.18)

                      Text {
                        id: btBtnText
                        anchors.centerIn: parent
                        text: card.isBusy
                          ? (card.dev.connected ? "Disconnecting..." : "Connecting...")
                          : (card.dev.connected ? "Disconnect" : "Connect")
                        color: (!card.dev.connected && !card.isBusy) ? root.bgPopup : root.fgPopup
                        font.family: root.fontFamily
                        font.pixelSize: Style.font.caption
                        font.bold: !card.dev.connected
                      }

                      MouseArea {
                        id: btMouse
                        anchors.fill: parent
                        hoverEnabled: true
                        enabled: !card.isBusy
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.toggleBluetooth(card.dev)
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }
    }
  }
}
