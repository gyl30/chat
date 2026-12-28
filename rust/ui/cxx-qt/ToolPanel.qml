pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Popup {
    id: panel
    required property var skin
    required property var page
    required property var dispatch
    required property var preview
    parent: Overlay.overlay
    anchors.centerIn: parent
    width: Math.min(700, parent.width - 48)
    height: Math.min(760, parent.height - 48)
    padding: 20
    modal: true
    focus: true
    closePolicy: Popup.NoAutoClose
    visible: page.title.length > 0
    background: Rectangle {
        color: panel.skin.colors.panel
        radius: panel.skin.metrics.radius.large
        border.color: panel.skin.colors.border
    }

    contentItem: ColumnLayout {
        spacing: 12
        Keys.onEscapePressed: panel.dispatch({type: "tool_back", generation: panel.page.generation})
        RowLayout {
            ActionButton {
                id: back
                skin: panel.skin
                text: "返回"
                onClicked: panel.dispatch({type: "tool_back", generation: panel.page.generation})
            }
            Label {
                Layout.fillWidth: true
                text: panel.page.title
                textFormat: Text.PlainText
                font.pixelSize: panel.skin.metrics.font.title
                font.bold: true
                elide: Text.ElideRight
            }
            Label { visible: panel.page.busy; text: "处理中…"; color: panel.skin.colors.text_secondary }
            ActionButton {
                skin: panel.skin
                text: "关闭"
                onClicked: panel.dispatch({type: "tool_close", generation: panel.page.generation})
            }
        }
        Label {
            Layout.fillWidth: true
            visible: text.length > 0
            text: panel.page.error
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 4
            elide: Text.ElideRight
            color: panel.skin.colors.danger
        }
        ScrollView {
            id: scroll
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            clip: true
            ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
            ColumnLayout {
                width: scroll.availableWidth - 14
                spacing: 10
                Repeater {
                    model: panel.page.rows
                    onModelChanged: {
                        scroll.contentItem.contentY = 0
                        if (panel.visible)
                            back.forceActiveFocus()
                    }
                    delegate: ColumnLayout {
                        id: row
                        required property int index
                        required property var modelData
                        readonly property bool input: modelData.kind === "field" || modelData.kind === "secret"
                        readonly property bool multiline: modelData.kind === "text"
                        readonly property bool note: modelData.kind === "note"
                        Layout.fillWidth: true
                        spacing: 6
                        Label {
                            Layout.fillWidth: true
                            visible: row.input || row.multiline || row.note
                            text: row.modelData.label
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                            font.bold: true
                        }
                        Field {
                            Layout.fillWidth: true
                            skin: panel.skin
                            visible: row.input
                            readOnly: panel.page.busy
                            Accessible.name: row.modelData.label
                            echoMode: row.modelData.kind === "secret" ? TextInput.Password : TextInput.Normal
                            text: row.input ? row.modelData.detail : ""
                            onTextEdited: panel.dispatch({type: "tool_input", generation: panel.page.generation,
                                                          index: row.index, text: text})
                        }
                        Loader {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 120
                            active: row.multiline
                            visible: active
                            sourceComponent: ScrollView {
                                clip: true
                                TextArea {
                                    id: area
                                    textFormat: TextEdit.PlainText
                                    wrapMode: TextEdit.Wrap
                                    selectByMouse: true
                                    padding: 10
                                    font.pixelSize: panel.skin.metrics.font.body
                                    color: panel.skin.colors.text
                                    selectionColor: panel.skin.colors.link
                                    readOnly: panel.page.busy
                                    Accessible.name: row.modelData.label
                                    text: row.modelData.detail
                                    background: Rectangle {
                                        radius: panel.skin.metrics.radius.medium
                                        color: panel.skin.colors.surface
                                        border.width: area.activeFocus ? 2 : 1
                                        border.color: area.activeFocus ? panel.skin.colors.focus : panel.skin.colors.input_border
                                    }
                                    // 载入初始内容也会触发此信号，只上报用户的输入。
                                    onTextChanged: {
                                        if (activeFocus)
                                            panel.dispatch({type: "tool_input", generation: panel.page.generation,
                                                            index: row.index, text: text})
                                    }
                                }
                            }
                        }
                        Label {
                            Layout.fillWidth: true
                            visible: row.note && text.length > 0
                            text: row.note ? row.modelData.detail : ""
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                            color: panel.skin.colors.text_secondary
                        }
                        Image {
                            visible: row.modelData.kind === "image" || row.modelData.kind === "canvas"
                            source: visible ? row.modelData.detail : ""
                            fillMode: Image.PreserveAspectFit
                            Accessible.name: row.modelData.label
                            Layout.maximumWidth: 480
                            Layout.maximumHeight: 320
                            MouseArea {
                                anchors.centerIn: parent
                                width: parent.paintedWidth
                                height: parent.paintedHeight
                                enabled: row.modelData.kind === "canvas" && !panel.page.busy
                                preventStealing: true
                                cursorShape: !panel.page.zoomable ? Qt.CrossCursor
                                             : pressed ? Qt.ClosedHandCursor : Qt.OpenHandCursor
                                property var points: []
                                Image {
                                    id: ink
                                    anchors.fill: parent
                                    cache: false
                                }
                                function sample(mouse) {
                                    return [mouse.x * parent.sourceSize.width / width,
                                            mouse.y * parent.sourceSize.height / height]
                                }
                                onPressed: mouse => points = [sample(mouse)]
                                onWheel: wheel => {
                                    const dy = wheel.angleDelta.y || wheel.pixelDelta.y
                                    wheel.accepted = panel.page.zoomable && dy !== 0
                                    if (wheel.accepted)
                                        panel.dispatch({type: "tool_zoom", generation: panel.page.generation, zoom_in: dy > 0})
                                }
                                onPositionChanged: mouse => {
                                    if (pressed && !panel.page.zoomable && points.length < 8191) {
                                        points.push(sample(mouse))
                                        ink.source = panel.preview(panel.page.generation, points)
                                    }
                                }
                                onCanceled: { ink.source = ""; points = [] }
                                onReleased: mouse => {
                                    if (!points.length)
                                        return
                                    ink.source = ""
                                    points.push(sample(mouse))
                                    panel.dispatch({type: "tool_stroke", generation: panel.page.generation, points: points})
                                }
                            }
                        }
                        ItemDelegate {
                            id: action
                            Shortcut {
                                enabled: panel.visible && action.enabled && !!row.modelData.shortcut
                                sequence: row.modelData.shortcut ? "Ctrl+" + row.modelData.shortcut.toUpperCase() : ""
                                autoRepeat: false
                                onActivated: action.clicked()
                            }
                            Layout.fillWidth: true
                            visible: !row.note && !row.input && !row.multiline && row.modelData.kind !== "image" && row.modelData.kind !== "canvas"
                            enabled: !panel.page.busy
                            padding: 12
                            Accessible.name: row.modelData.label
                            onClicked: panel.dispatch({type: "tool_click", generation: panel.page.generation,
                                                       index: row.index})
                            background: Rectangle {
                                color: action.down || action.hovered ? panel.skin.colors.selected : panel.skin.colors.subtle
                                radius: panel.skin.metrics.radius.medium
                                border.color: action.visualFocus ? panel.skin.colors.focus : "transparent"
                            }
                            contentItem: ColumnLayout {
                                Label {
                                    Layout.fillWidth: true
                                    text: row.modelData.label
                                    textFormat: Text.PlainText
                                    wrapMode: Text.Wrap
                                    color: row.modelData.kind === "danger" ? panel.skin.colors.danger : panel.skin.colors.link
                                }
                                Label {
                                    Layout.fillWidth: true
                                    visible: text.length > 0
                                    text: action.visible ? row.modelData.detail : ""
                                    textFormat: Text.PlainText
                                    wrapMode: Text.Wrap
                                    color: panel.skin.colors.text_secondary
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
