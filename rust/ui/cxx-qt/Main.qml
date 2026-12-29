pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Chat.Desktop

ApplicationWindow {
    id: window
    objectName: "chatMainWindow"
    width: 1080
    height: 740
    minimumWidth: 820
    minimumHeight: 560
    title: "Chat · CXX-Qt"
    visible: true
    color: window.skin.colors.canvas
    font.pixelSize: window.skin.metrics.font.body
    palette.windowText: window.skin.colors.text
    palette.text: window.skin.colors.text

    ChatBridge { id: bridge }
    onClosing: function(event) {
        if (bridge.hide_on_close()) {
            event.accepted = false
            hide()
        }
    }
    readonly property var catalog: JSON.parse(bridge.themes())
    property int appearance: catalog.index
    readonly property var skin: catalog.themes[appearance === catalog.system && Qt.styleHints.colorScheme === Qt.Dark
                                               ? catalog.dark : appearance]
    readonly property var installedFonts: Qt.fontFamilies()
    font.family: skin.metrics.font.families.find(name => installedFonts.includes(name))
                 || ""
    palette.window: skin.colors.panel
    palette.base: skin.colors.surface
    palette.button: skin.colors.subtle
    palette.buttonText: skin.colors.text
    palette.highlight: skin.colors.selected
    palette.highlightedText: skin.colors.text
    palette.light: skin.colors.surface
    palette.mid: skin.colors.border
    palette.dark: skin.colors.input_border
    property var chat: JSON.parse(bridge.snapshot())
    property bool discovering: false

    readonly property bool canNavigate: chat.user !== "0" && !discovering
                                        && !accountMenu.visible && !toolPanel.visible && !conversation.confirming
    Shortcut {
        sequences: ["Ctrl+Tab", "Alt+Down"]
        enabled: window.canNavigate
        onActivated: window.dispatch({type: "adjacent", previous: false})
    }
    Shortcut {
        sequences: ["Ctrl+Shift+Tab", "Alt+Up"]
        enabled: window.canNavigate
        onActivated: window.dispatch({type: "adjacent", previous: true})
    }

    Shortcut { sequence:"Ctrl+F"; enabled:window.canNavigate; onActivated: {
        window.dispatch({type:"search_key",key:"scope"})
        roomSearch.forceActiveFocus()
        roomSearch.clear()
    }}
    Shortcut {
        sequence: "Escape"
        enabled: window.canNavigate
        autoRepeat: false
        onActivated: {
            if (roomSearch.activeFocus && roomSearch.text.length) {
                roomSearch.clear()
                return
            }
            window.dispatch(roomSearch.activeFocus ? {type:"search_key", key:"escape"} : {type:"escape"})
            if (window.chat.active === "0") roomSearch.forceActiveFocus()
        }
    }
    Shortcut { sequence:"Ctrl+Shift+F"; enabled:window.canNavigate; onActivated:window.dispatch({type:"search"}) }
    Shortcut { sequence:"Ctrl+Alt+A"; enabled:window.canNavigate; onActivated:window.dispatch({type:"capture"}) }
    Shortcut { sequence:"Ctrl+Shift+V"; enabled:window.canNavigate; onActivated:window.dispatch({type:"paste_picture"}) }
    Shortcut { sequence:"F3"; enabled:window.canNavigate; onActivated:window.dispatch({type:"search_key",key:"next"}) }
    Shortcut { sequence:"Shift+F3"; enabled:window.canNavigate; onActivated:window.dispatch({type:"search_key",key:"previous"}) }

    function refresh() {
        const next = JSON.parse(bridge.snapshot())
        next.rooms = next.sidebar
        const switched = next.active !== chat.active || next.user !== chat.user
        if (switched)
            discovering = false
        for (const key of ["rooms", "messages", "sending", "channels"]) {
            if (JSON.stringify(next[key]) === JSON.stringify(chat[key]))
                next[key] = chat[key]
        }
        if (next.messages !== chat.messages || next.sending !== chat.sending)
            conversation.recordPosition(next.active)
        if (next.tools.generation === chat.tools.generation && next.tools.title === chat.tools.title)
            next.tools.rows = chat.tools.rows
        chat = next
        if (next.user === "0")
            roomSearch.clear()
        if (switched && next.active !== "0")
            Qt.callLater(rooms.revealActive)
    }

    function dispatch(action) {
        const accepted = bridge.dispatch(JSON.stringify(action))
        if (action.type !== "edit" && action.type !== "seen" && action.type !== "viewport" && action.type !== "tool_input")
            refresh()
        return accepted
    }

    Timer {
        running: true
        repeat: true
        interval: 130
        onTriggered: {
            if (window.active && !window.discovering && !accountMenu.visible && !toolPanel.visible)
                conversation.reportSeen()
            if (bridge.poll())
                window.refresh()
            const action = bridge.window_action()
            if (action === "show") {
                if (window.visibility === Window.Minimized) window.showNormal()
                else window.show()
                window.raise()
                bridge.activate_window()
                window.requestActivate()
            } else if (action === "quit") Qt.quit()
        }
    }

    ToolPanel {
        id: toolPanel
        skin: window.skin
        page: window.chat.tools
        preview: (generation, points) => bridge.stroke_preview(generation, JSON.stringify(points))
        dispatch: window.dispatch
    }

    header: Rectangle {
        visible: window.chat.notice.length > 0
        implicitHeight: notice.implicitHeight + 24
        color: window.skin.colors.danger_soft
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 20
            anchors.rightMargin: 20
            Label {
                id: notice
                Layout.fillWidth: true
                text: window.chat.notice
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 4
                elide: Text.ElideRight
                color: window.skin.colors.text
            }
            ActionButton { skin: window.skin; text: "关闭"; onClicked: window.dispatch({type: "dismiss"}) }
        }
    }

    Loader {
        anchors.centerIn: parent
        active: window.chat.user === "0"
        focus: true
        sourceComponent: Login { skin: window.skin; chat: window.chat; dispatch: window.dispatch }
    }

    component SidebarButton: ToolButton {
        id: tool
        display: AbstractButton.IconOnly
        icon.color: window.skin.colors.navigation_icon
        icon.width: window.skin.metrics.icon.toolbar
        icon.height: window.skin.metrics.icon.toolbar
        padding: 0
        ToolTip.text: tool.text
        ToolTip.visible: tool.hovered && !accountMenu.visible
        ToolTip.delay: 500
        background: Rectangle {
            color: tool.down ? window.skin.colors.selected
                   : tool.hovered ? window.skin.colors.canvas_hover : "transparent"
            radius: window.skin.metrics.radius.medium
            border.color: tool.visualFocus ? window.skin.colors.focus : "transparent"
        }
    }

    WorkspaceTitle {
        id: workspaceTitle
        visible: window.chat.user !== "0" && !window.discovering
        skin: window.skin
        chat: window.chat
        x: bar.show_title ? 0 : workspace.x
        width: parent.width - x
        readonly property int statusHeight: visible && !bar.show_title ? height : 0
    }

    RowLayout {
        anchors.fill: parent
        anchors.topMargin: workspaceTitle.visible && workspaceTitle.bar.show_title ? workspaceTitle.height : 0
        visible: window.chat.user !== "0"
        spacing: 0
        Rectangle {
            Layout.fillHeight: true
            Layout.preferredWidth: window.skin.metrics.sidebar.width
            color: window.skin.colors.chat_sidebar
            Header {
                width: parent.width
                height: implicitHeight + workspaceTitle.statusHeight
                skin: window.skin
            }
            ColumnLayout {
                anchors.fill: parent
                spacing: 0
                RowLayout {
                    id: tools
                    readonly property var sizes: window.skin.metrics.sidebar
                    Layout.fillWidth: true
                    Layout.leftMargin: sizes.header_margins[0]
                    Layout.topMargin: sizes.header_margins[1] + workspaceTitle.statusHeight / 2
                    Layout.rightMargin: sizes.header_margins[2]
                    Layout.bottomMargin: sizes.header_margins[3] + workspaceTitle.statusHeight / 2
                    spacing: sizes.header_spacing
                    SidebarButton {
                        Layout.preferredWidth: tools.sizes.menu_button
                        Layout.preferredHeight: tools.sizes.menu_button
                        text: "账户菜单"
                        icon.source: "qrc:/sidebar/menu.svg"
                        onClicked: accountMenu.open()
                        Popup {
                            id: accountMenu
                            width: 224
                            y: parent.height
                            focus: true
                            modal: true
                            dim: false
                            padding: 12
                            onOpened: themeChoice.forceActiveFocus()
                            background: Rectangle {
                                radius: window.skin.metrics.radius.medium
                                color: window.skin.colors.panel
                                border.color: window.skin.colors.border
                            }
                            contentItem: ColumnLayout {
                                spacing: 8
                                Label {
                                    Layout.fillWidth: true
                                    text: window.chat.username + (window.chat.online ? " · 在线" : " · 离线")
                                    textFormat: Text.PlainText
                                    color: window.skin.colors.text
                                    elide: Text.ElideMiddle
                                    font.bold: true
                                }
                                Label { text: "外观主题"; color: window.skin.colors.text_secondary }
                                ComboBox {
                                    id: themeChoice
                                    Layout.fillWidth: true
                                    Accessible.name: "外观主题"
                                    model: window.catalog.labels
                                    currentIndex: window.appearance
                                    onActivated: index => {
                                        if (bridge.save_theme(index))
                                            window.appearance = index
                                        else {
                                            currentIndex = window.appearance
                                            console.warn("无法保存主题")
                                        }
                                    }
                                }
                                ActionButton {
                                    Layout.fillWidth: true
                                    skin: window.skin
                                    text: "工具"
                                    onClicked: {
                                        accountMenu.close()
                                        window.dispatch({type: "tools"})
                                    }
                                }
                                ActionButton {
                                    Layout.fillWidth: true
                                    skin: window.skin
                                    text: "刷新会话"
                                    onClicked: {
                                        accountMenu.close()
                                        window.dispatch({type: "refresh"})
                                    }
                                }
                                ActionButton {
                                    Layout.fillWidth: true
                                    skin: window.skin
                                    text: "退出登录"
                                    onClicked: {
                                        accountMenu.close()
                                        window.dispatch({type: "logout"})
                                    }
                                }
                            }
                        }
                    }
                    Field {
                        id: roomSearch
                        skin: window.skin
                        Layout.fillWidth: true
                        Layout.preferredHeight: tools.sizes.menu_button - 2
                        leftPadding: 34
                        placeholderText: "搜索"
                        Accessible.name: "搜索会话"
                        onTextChanged: {
                            if (window.chat.user !== "0")
                                window.dispatch({type: "filter_rooms", query: text})
                        }
                        onAccepted: window.dispatch({type: "search_key",key:"enter"})
                        Keys.onDownPressed: window.dispatch({type:"search_key",key:"down"})
                        Keys.onUpPressed: window.dispatch({type:"search_key",key:"up"})
                        background: Rectangle {
                            radius: window.skin.metrics.radius.large
                            color: window.skin.colors.surface
                            border.color: roomSearch.activeFocus ? window.skin.colors.focus : window.skin.colors.border
                        }
                        ToolButton {
                            anchors.left: parent.left
                            anchors.verticalCenter: parent.verticalCenter
                            width: 30
                            height: parent.height
                            text: "搜索会话"
                            display: AbstractButton.IconOnly
                            icon.source: "qrc:/sidebar/search.svg"
                            icon.color: window.skin.colors.text_secondary
                            icon.width: 16
                            icon.height: 16
                            background: null
                            focusPolicy: Qt.NoFocus
                            onClicked: roomSearch.forceActiveFocus()
                        }
                    }
                    SidebarButton {
                        Layout.preferredWidth: tools.sizes.add_button
                        Layout.preferredHeight: tools.sizes.add_button
                        text: "发现频道"
                        icon.source: "qrc:/sidebar/plus.svg"
                        onClicked: window.discovering = true
                    }
                }
                Label {
                    Layout.topMargin: 12
                    Layout.alignment: Qt.AlignHCenter
                    visible: !rooms.count && roomSearch.text.trim().length > 0
                    text: "没有匹配的会话"
                    color: window.skin.colors.text_secondary
                }
                ListView {
                    id: rooms
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    model: window.chat.rooms
                    function revealActive() {
                        const selected = model.findIndex(room => room.selected)
                        const index = selected >= 0 ? selected : model.findIndex(room => room.id === window.chat.active)
                        if (index >= 0)
                            positionViewAtIndex(index, ListView.Contain)
                    }
                    onModelChanged: Qt.callLater(revealActive)
                    ScrollBar.vertical: ScrollBar {}
                    delegate: ItemDelegate {
                        id: room
                        required property var modelData
                        width: rooms.width
                        DragHandler {
                            id: dragRoom
                            enabled: room.modelData.key.startsWith("r")
                            target: dragLabel
                            onActiveChanged: {
                                if (!active) {
                                    dragLabel.Drag.drop()
                                    dragLabel.x = 0
                                    dragLabel.y = 0
                                }
                            }
                        }
                        Label {
                            id: dragLabel
                            visible: dragRoom.active
                            text: room.modelData.title
                            textFormat: Text.PlainText
                            Drag.active: dragRoom.active
                            Drag.source: room
                            Drag.hotSpot.x: dragRoom.centroid.pressPosition.x
                            Drag.hotSpot.y: dragRoom.centroid.pressPosition.y
                        }
                        DropArea {
                            anchors.fill: parent
                            enabled: /^[fr]/.test(room.modelData.key)
                            onDropped: drop => {
                                if (drop.source && drop.source.modelData)
                                    window.dispatch({type:"drop_room",id:drop.source.modelData.id,target:room.modelData.key})
                            }
                        }
                        readonly property var metrics: window.skin.metrics.conversation
                        height: metrics.row_height
                        leftPadding: metrics.left
                        rightPadding: metrics.right
                        verticalPadding: 0
                        Accessible.description: modelData.peer_online ? "在线" : ""
                        onClicked: {
                            window.discovering = false
                            window.dispatch({type: "sidebar", key: modelData.key})
                        }
                        background: Rectangle {
                            id: roomBackground
                            color: !window.discovering && (room.modelData.selected || (room.modelData.id !== "0" && room.modelData.id === window.chat.active))
                                   ? window.skin.colors.selected
                                   : room.hovered || room.visualFocus ? window.skin.colors.canvas_hover : window.skin.colors.chat_sidebar
                        }
                        contentItem: RowLayout {
                            spacing: room.metrics.text_left - room.metrics.left - room.metrics.avatar
                            Avatar {
                                skin: window.skin
                                dataItem: room.modelData
                                edge: room.metrics.avatar
                                textSize: 17
                                Rectangle {
                                    visible: room.modelData.peer_online
                                    width: 12
                                    height: width
                                    x: parent.width - 4 - radius
                                    y: parent.height - 4 - radius
                                    radius: width / 2
                                    color: window.skin.colors.online
                                    border.width: 2
                                    border.color: roomBackground.color
                                }
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 4
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Label {
                                        Layout.fillWidth: true
                                        text: (room.modelData.channel ? "# " : "") + room.modelData.title
                                        textFormat: Text.PlainText
                                        font.pixelSize: window.skin.metrics.font.title
                                        font.weight: Font.DemiBold
                                        elide: Text.ElideRight
                                    }
                                    Label {
                                        text: room.modelData.time
                                        color: window.skin.colors.text_muted
                                        font.pixelSize: window.skin.metrics.font.small
                                    }
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    Layout.minimumHeight: room.metrics.unread_height
                                    spacing: 8
                                    Label {
                                        Layout.fillWidth: true
                                        text: room.modelData.preview
                                        textFormat: Text.PlainText
                                        color: window.skin.colors.text_muted
                                        font.pixelSize: window.skin.metrics.font.meta
                                        maximumLineCount: 1
                                        elide: Text.ElideRight
                                    }
                                    Label {
                                        visible: room.modelData.unread_label.length > 0
                                        text: room.modelData.unread_label
                                        color: window.skin.colors.on_accent
                                        Layout.minimumWidth: room.metrics.unread_height
                                        Layout.preferredHeight: room.metrics.unread_height
                                        horizontalAlignment: Text.AlignHCenter
                                        verticalAlignment: Text.AlignVCenter
                                        leftPadding: room.metrics.unread_padding
                                        rightPadding: room.metrics.unread_padding
                                        font.pixelSize: window.skin.metrics.font.small
                                        font.bold: true
                                        background: Rectangle { radius: height / 2; color: window.skin.colors.accent }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Rectangle {
            Layout.preferredWidth: 1
            Layout.fillHeight: true
            color: window.skin.colors.border
        }
        StackLayout {
            id: workspace
            Layout.topMargin: workspaceTitle.statusHeight
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: window.discovering ? 1 : 0
            Conversation { skin: window.skin; id: conversation; chat: window.chat; dispatch: window.dispatch; picture: id => bridge.picture(id) }
            Channels {
                skin: window.skin
                chat: window.chat
                dispatch: window.dispatch
                onClosed: window.discovering = false
            }
        }
    }
}
