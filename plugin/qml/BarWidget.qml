import QtQuick
import QtQuick.Controls
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// Bar icon and panel for omamacro, the text macro tool.
//
// The icon shows whether omamacro is listening. The panel lists the macros,
// adds, changes and removes them, and holds the on/off switch. Every change
// goes through the `omamacro` command, which owns the macros file; nothing
// here reads keys. Text from the command and its state file is untrusted and
// only ever drawn as plain text.
Panel {
  id: root
  moduleName: "wizwam.omamacro"
  ipcTarget: "wizwam.omamacro"

  property var daemon: Model.parseStatus("")
  property var macros: []
  property string errorText: ""
  property bool missing: false
  property string editing: ""
  property int cursorRow: -1
  // Set by tests and `omarchy agent look plugin --set` to draw a state
  // without running omamacro.
  property var demoStatus: ""
  property var demoMacros: ""
  readonly property bool demo: demoStatus !== "" || demoMacros !== ""

  // --set hands over JSON already parsed; a test may pass it as text.
  function demoText(value) { return typeof value === "string" ? value : JSON.stringify(value) }

  readonly property string stateName: Model.stateName(daemon)
  readonly property bool listening: stateName === "listening"
  readonly property bool busy: action.running

  readonly property color foreground: bar ? bar.foreground : Commons.Color.foreground
  readonly property color urgent: bar ? bar.urgent : Commons.Color.urgent
  readonly property color dim: Qt.darker(foreground, 1.55)
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("../i18n") }

  readonly property string statusText: {
    if (missing) return strings.t("error.missing")
    return strings.t("status." + stateName)
  }

  onDemoStatusChanged: if (demoStatus !== "") daemon = Model.parseStatus(demoText(demoStatus))
  onDemoMacrosChanged: if (demoMacros !== "") macros = Model.parseMacros(demoText(demoMacros))

  onOpenedChanged: {
    if (!opened) return
    cursorRow = -1
    errorText = ""
    refresh()
    Qt.callLater(function() { keyCatcher.forceActiveFocus() })
  }

  Component.onCompleted: refresh()

  readonly property string findCommand: 'bin=$(command -v omamacro || echo "$HOME/.local/bin/omamacro"); '

  // Arguments reach omamacro as separate words, never through a shell string.
  function command(args) {
    return ["sh", "-c", findCommand + 'exec "$bin" "$@"', "omamacro"].concat(args)
  }

  // The same for a command whose answer is read: cut off at 8 MB before it
  // reaches the shell, and given up on after 5 seconds.
  function query(args) {
    var ask = findCommand + '[ -x "$bin" ] || exit 127; timeout 5 "$bin" "$@" | head -c 8388608'
    return ["sh", "-c", ask, "omamacro"].concat(args)
  }

  function refresh() {
    if (demo) return
    stateView.reload()
    probe.running = false
    probe.command = query(["status", "--json"])
    probe.running = true
    lister.running = false
    lister.command = query(["list", "--json"])
    lister.running = true
  }

  function run(args) {
    if (action.running) return
    errorText = ""
    action.command = args
    action.running = true
  }

  // The switch: start omamacro when it is off, otherwise pause or resume it.
  function flip() {
    if (!daemon.running) run(["systemctl", "--user", "start", "omamacro.service"])
    else run(command([daemon.paused ? "resume" : "pause"]))
  }

  function clearForm() {
    editing = ""
    triggerField.text = ""
    replaceField.text = ""
    wordSwitch.checked = true
  }

  function edit(index) {
    var m = macros[index]
    if (!m) return
    editing = m.trigger
    triggerField.text = m.trigger
    replaceField.text = m.replace
    wordSwitch.checked = m.word
    replaceField.forceActiveFocus()
  }

  function save() {
    // While another change is running nothing here would be saved, and the
    // old macro must not be dropped as if it had been.
    if (busy || triggerField.text === "" || replaceField.text === "") return
    if (editing !== triggerField.text && Model.hasTrigger(macros, triggerField.text)) {
      errorText = strings.t("error.taken").arg(triggerField.text)
      return
    }
    // Renaming a macro: drop the old trigger once the new one is saved.
    // The new one stays turned off if the old one was.
    pendingRemove = editing !== "" && editing !== triggerField.text ? editing : ""
    var on = true
    for (var i = 0; i < macros.length; i++)
      if (macros[i].trigger === editing) on = macros[i].enabled
    saving = true
    run(command(Model.addArgs(triggerField.text, replaceField.text, wordSwitch.checked, on)))
  }

  function remove(index) {
    var m = macros[index]
    if (m) run(command(Model.removeArgs(m.trigger)))
  }

  // Turn one macro on or off. It stays in the list either way.
  function flipMacro(index) {
    var m = macros[index]
    if (m) run(command(Model.enableArgs(m.trigger, !m.enabled)))
  }

  property bool saving: false
  property string pendingRemove: ""

  // omamacro's state file, for an icon that follows a pause made elsewhere.
  FileView {
    id: stateView
    path: Model.statePath(Quickshell.env("XDG_RUNTIME_DIR"))
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: if (!root.demo) root.daemon = Model.parseStatus(text())
  }

  Process {
    id: probe
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: if (!root.demo) root.daemon = Model.parseStatus(text)
    }
    onExited: function(code) { root.missing = code === 127 }
  }

  Process {
    id: lister
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: if (!root.demo) root.macros = Model.parseMacros(text)
    }
  }

  Process {
    id: action
    stderr: StdioCollector { id: actionErrors; waitForEnd: true }
    onExited: function(code) {
      var wasSaving = root.saving
      root.saving = false
      if (code !== 0) {
        root.pendingRemove = ""
        root.errorText = Model.errorMessage(actionErrors.text) || strings.t("error.generic")
      } else if (wasSaving) {
        var old = root.pendingRemove
        root.pendingRemove = ""
        root.clearForm()
        if (old !== "") {
          Qt.callLater(function() { root.run(root.command(Model.removeArgs(old))) })
          return
        }
      }
      settle.restart()
      root.refresh()
    }
  }

  // omamacro takes a moment to start listening.
  Timer { id: settle; interval: 600; onTriggered: root.refresh() }

  // The gear: in colour while omamacro listens, grey while it does not.
  component GearIcon: Image {
    property real size: Style.font.icon
    width: size
    height: size
    source: Qt.resolvedUrl(root.listening ? "../icons/gear.png" : "../icons/gear-off.png")
    fillMode: Image.PreserveAspectFit
    smooth: true
    mipmap: true
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    iconComponent: Component { GearIcon { size: button.iconSize } }
    opacity: root.listening ? 1.0 : 0.6
    tooltipText: strings.t("tooltip." + root.stateName)
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) root.flip()
      else root.toggle()
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: button
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: keyCatcher
    contentWidth: panel.fittedContentWidth(Style.space(400))
    contentHeight: panel.fittedContentHeight(column.implicitHeight, Style.space(680))

    PanelKeyCatcher {
      id: keyCatcher
      anchors.fill: parent
      blocked: triggerField.activeFocus || replaceField.activeFocus
      onCloseRequested: root.close()
      onTabRequested: function(direction) { root.switchPanel(direction) }
      onMoveRequested: function(dx, dy) {
        if (dy === 0 || root.macros.length === 0) return
        root.cursorRow = Math.max(-1, Math.min(root.macros.length - 1, root.cursorRow + dy))
      }
      // On a macro, Space turns it on or off and Enter edits it. Enter sends
      // returnRequested first and then activateRequested.
      property bool returned: false
      onReturnRequested: returned = true
      onActivateRequested: {
        var enter = returned
        returned = false
        if (root.cursorRow < 0) root.flip()
        else if (enter) root.edit(root.cursorRow)
        else root.flipMacro(root.cursorRow)
      }
      onDeleteRequested: if (root.cursorRow >= 0) root.remove(root.cursorRow)
      onTextKey: function(text) {
        if (text === "a" || text === "n") {
          root.clearForm()
          triggerField.forceActiveFocus()
        }
      }

      Flickable {
        id: flick
        anchors.fill: parent
        contentWidth: width
        contentHeight: column.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height
        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

        Column {
          id: column
          width: flick.width
          spacing: Style.space(10)

          PanelHero {
            id: hero
            width: parent.width
            title: strings.t("title")
            meta: root.statusText
            foreground: root.foreground
            fontFamily: root.fontFamily
            iconOpacity: root.listening ? 1.0 : 0.5
            iconComponent: Component {
              GearIcon { size: Style.font.display }
            }
            trailingControl: Component {
              ToggleSwitch {
                checked: root.listening
                busy: root.busy
                hasCursor: root.cursorRow < 0 && keyCatcher.activeFocus
                foreground: root.foreground
                onToggled: root.flip()
              }
            }
          }

          Text {
            textFormat: Text.PlainText
            width: parent.width
            wrapMode: Text.WordWrap
            text: strings.t("privacy")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
          }

          Repeater {
            model: root.daemon.notes
            Text {
              required property string modelData
              textFormat: Text.PlainText
              width: column.width
              wrapMode: Text.WordWrap
              text: modelData
              color: root.urgent
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }
          }

          PanelSeparator { foreground: root.foreground }

          PanelSectionHeader {
            textFormat: Text.PlainText
            text: root.macros.length === 0 ? strings.t("macros")
              : strings.t("macros") + "  ·  " + strings.t("macros.count")
                .arg(Commons.I18n.formatNumber(Model.countEnabled(root.macros)))
                .arg(Commons.I18n.formatNumber(root.macros.length))
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          Text {
            visible: root.macros.length === 0
            textFormat: Text.PlainText
            width: parent.width
            text: strings.t("macros.empty")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
          }

          Repeater {
            model: root.macros
            Rectangle {
              id: row
              required property var modelData
              required property int index
              readonly property bool hot: rowMouse.containsMouse || root.cursorRow === index
              width: column.width
              implicitHeight: rowText.implicitHeight + Style.space(12)
              radius: Style.cornerRadius
              color: hot ? Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.08) : "transparent"

              MouseArea {
                id: rowMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.edit(row.index)
              }

              Column {
                id: rowText
                anchors.left: parent.left
                opacity: row.modelData.enabled ? 1.0 : 0.5
                anchors.right: removeButton.left
                anchors.verticalCenter: parent.verticalCenter
                anchors.leftMargin: Style.space(8)
                anchors.rightMargin: Style.space(8)
                spacing: Style.space(2)

                Text {
                  textFormat: Text.PlainText
                  width: parent.width
                  elide: Text.ElideRight
                  text: row.modelData.word ? row.modelData.trigger
                    : row.modelData.trigger + "  ·  " + strings.t("macro.anywhere")
                  color: root.foreground
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.body
                  font.bold: true
                }
                Text {
                  textFormat: Text.PlainText
                  width: parent.width
                  elide: Text.ElideRight
                  maximumLineCount: 1
                  text: row.modelData.error !== ""
                    ? strings.t("macro.notUsed").arg(row.modelData.error)
                    : row.modelData.preview
                  color: row.modelData.error !== "" ? root.urgent : root.dim
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.caption
                }
              }

              PanelActionButton {
                id: removeButton
                anchors.right: macroSwitch.left
                anchors.rightMargin: Style.space(4)
                anchors.verticalCenter: parent.verticalCenter
                opacity: row.hot ? 1.0 : 0.0
                enabled: !root.busy
                iconText: "\u{F0A7A}"
                tooltipText: strings.t("macro.remove")
                foreground: root.foreground
                hoverColor: root.urgent
                fontFamily: root.fontFamily
                onClicked: root.remove(row.index)
              }

              ToggleSwitch {
                id: macroSwitch
                anchors.right: parent.right
                anchors.rightMargin: Style.space(2)
                anchors.verticalCenter: parent.verticalCenter
                checked: row.modelData.enabled
                busy: root.busy
                hasCursor: root.cursorRow === row.index && keyCatcher.activeFocus
                foreground: root.foreground
                Accessible.role: Accessible.CheckBox
                Accessible.name: row.modelData.trigger
                Accessible.checked: checked
                onToggled: root.flipMacro(row.index)

                PanelToolTip {
                  visible: macroSwitch.containsMouse
                  text: strings.t(macroSwitch.checked ? "macro.turnOff" : "macro.turnOn")
                }
              }
            }
          }

          PanelSeparator { foreground: root.foreground }

          PanelSectionHeader {
            textFormat: Text.PlainText
            text: root.editing !== "" ? strings.t("form.change").arg(root.editing) : strings.t("form.add")
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          TextField {
            id: triggerField
            width: parent.width
            maximumLength: 32
            placeholderText: strings.t("form.trigger")
            foreground: root.foreground
            font.family: root.fontFamily
            KeyNavigation.tab: replaceField
            Keys.onEscapePressed: keyCatcher.forceActiveFocus()
            onAccepted: replaceField.forceActiveFocus()
          }

          TextField {
            id: replaceField
            width: parent.width
            maximumLength: 2000
            placeholderText: strings.t("form.replace")
            foreground: root.foreground
            font.family: root.fontFamily
            KeyNavigation.backtab: triggerField
            Keys.onEscapePressed: keyCatcher.forceActiveFocus()
            onAccepted: root.save()
          }

          Text {
            textFormat: Text.PlainText
            width: parent.width
            wrapMode: Text.WordWrap
            text: strings.t("form.hint")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
          }

          Item {
            width: parent.width
            implicitHeight: Math.max(wordSwitch.implicitHeight, saveButton.implicitHeight)

            ToggleSwitch {
              id: wordSwitch
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              checked: true
              cursorRing: false
              foreground: root.foreground
              onToggled: checked = !checked
            }
            Text {
              textFormat: Text.PlainText
              anchors.left: wordSwitch.right
              anchors.leftMargin: Style.space(8)
              anchors.right: formButtons.left
              anchors.rightMargin: Style.space(8)
              anchors.verticalCenter: parent.verticalCenter
              elide: Text.ElideRight
              text: strings.t("form.word")
              color: root.foreground
              font.family: root.fontFamily
              font.pixelSize: Style.font.body
            }
            Row {
              id: formButtons
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.space(6)

              Button {
                visible: root.editing !== "" || triggerField.text !== "" || replaceField.text !== ""
                text: strings.t("form.cancel")
                foreground: root.foreground
                fontFamily: root.fontFamily
                onClicked: root.clearForm()
              }
              Button {
                id: saveButton
                bordered: true
                enabled: !root.busy && triggerField.text !== "" && replaceField.text !== ""
                opacity: enabled ? 1.0 : 0.5
                text: strings.t("form.save")
                foreground: root.foreground
                fontFamily: root.fontFamily
                onClicked: root.save()
              }
            }
          }

          Text {
            visible: root.errorText !== ""
            textFormat: Text.PlainText
            width: parent.width
            wrapMode: Text.WordWrap
            text: root.errorText
            color: root.urgent
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
          }
        }
      }
    }
  }
}
