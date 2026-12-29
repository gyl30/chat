pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Shapes

Item {
    id: panel
    required property var skin
    required property var chat
    required property var dispatch
    required property var picture
    readonly property string active: chat.active === "0" ? "" : chat.active

    Item {
        id: wallpaper
        visible: !!panel.active && panel.chat.background !== "solid"
        x: messages.x + messages.parent.x
        y: messages.y + messages.parent.y
        width: messages.width
        height: messages.height
        readonly property string role: "background_" + panel.chat.background
        Shape {
            anchors.fill: parent
            ShapePath {
                strokeWidth: -1
                fillGradient: LinearGradient {
                    x1: 0; y1: 0; x2: wallpaper.width; y2: wallpaper.height
                    GradientStop { position: 0; color: panel.skin.colors[wallpaper.role + "_start"] || panel.skin.colors.canvas }
                    GradientStop { position: 1; color: panel.skin.colors[wallpaper.role + "_end"] || panel.skin.colors.canvas }
                }
                PathLine { x: wallpaper.width; y: 0 }
                PathLine { x: wallpaper.width; y: wallpaper.height }
                PathLine { x: 0; y: wallpaper.height }
                PathLine { x: 0; y: 0 }
            }
        }
        Image {
            anchors.fill: parent
            source: "qrc:/background/linework.svg"
            sourceSize.width: panel.skin.metrics.chat.pattern_tile
            sourceSize.height: panel.skin.metrics.chat.pattern_tile
            fillMode: Image.Tile
            opacity: panel.skin.pattern_opacity
        }
    }

    readonly property bool confirming: confirm.visible

    onActiveChanged: confirm.close()
    onChatChanged: {
        if (composer.text !== chat.draft) {
            composer.syncing = true
            composer.text = chat.draft
            composer.syncing = false
        }
    }

    function formatted(runs) {
        return runs.map(run => {
            let text = run.text.replace(/&/g, "&amp;").replace(/</g, "&lt;")
                               .replace(/>/g, "&gt;").replace(/\n/g, "<br>")
            if (run.bold) text = "<b>" + text + "</b>"
            if (run.italic) text = "<i>" + text + "</i>"
            if (run.strike) text = "<s>" + text + "</s>"
            if (run.code) text = "<tt>" + text + "</tt>"
            if (run.quote) text = '<font color="' + skin.colors.text_secondary + '">' + text + "</font>"
            if (run.link !== null) text = '<a href="' + run.link + '">' + text + "</a>"
            // 富文本默认会合并空白，这里按原样显示缩进和连续空格。
            return '<span style="white-space:pre-wrap">' + text + "</span>"
        }).join("")
    }

    function send() {
        if (chat.writable)
            dispatch({type: "send", text: composer.text})
    }

    property int revision: -1
    function reportSeen() {
        if (!visible || !active || confirm.visible || messages.moving || !messages.count) return
        if (revision !== chat.anchor_revision) {
            revision = chat.anchor_revision
            if (chat.anchor === "0") {
                messages.scrollToLatest()
            } else {
                const index = messages.rows.findIndex(m => m.id === chat.anchor)
                if (index < 0) return
                messages.forceLayout()
                messages.positionViewAtIndex(index, ListView.Beginning)
                const item = messages.itemAtIndex(index)
                if (item) messages.contentY = Math.max(messages.originY,
                    Math.min(messages.originY + messages.contentHeight - messages.height, item.y - chat.anchor_offset))
            }
            return
        }
        const first = messages.indexAt(1, messages.contentY + 1)
        if (first < 0) return
        let seen
        for (let i = first; i < messages.count; ++i) {
            const row = messages.itemAtIndex(i)
            if (!row || row.height <= 0 || row.objectName !== messages.rows[i].id) break
            const y = row.y - messages.contentY
            if (i === first)
                dispatch({type:"viewport",id:active,top:row.objectName,offset:Math.round(y),bottom:messages.atYEnd})
            if (y + row.height > messages.height + 1) break
            seen = row.objectName
        }
        if (seen) dispatch({type:"seen",id:active,message:seen})
    }

    function recordPosition(nextActive) {
        messages.followLatest = nextActive !== active || !messages.count || messages.atYEnd
        messages.offset = messages.contentY - messages.originY
    }

    Label {
        visible: !panel.active
        anchors.centerIn: parent
        text: panel.chat.read_only_hint
        textFormat: Text.PlainText
        color: panel.skin.colors.text_secondary
    }

    ColumnLayout {
        visible: !!panel.active
        anchors.fill: parent
        spacing: 0
        Header {
            skin: panel.skin
            Layout.fillWidth: true
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: panel.skin.metrics.message.side_margin
                anchors.rightMargin: anchors.leftMargin
                spacing: panel.skin.metrics.chat.header_spacing
                Avatar {
                    skin: panel.skin
                    dataItem: panel.chat
                    edge: panel.skin.metrics.chat.title_icon
                    Layout.leftMargin: (panel.skin.metrics.chat.title_button - edge) / 2
                    Layout.rightMargin: Layout.leftMargin
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Label {
                        Layout.fillWidth: true
                        text: panel.chat.title
                        textFormat: Text.PlainText
                        font.pixelSize: panel.skin.metrics.font.large
                        font.bold: true
                        elide: Text.ElideRight
                    }
                    Label {
                        visible: text.length > 0
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        text: panel.chat.subtitle
                        textFormat: Text.PlainText
                        color: panel.skin.colors.text_secondary
                        font.pixelSize: panel.skin.metrics.font.meta
                    }
                }
                ActionButton { skin: panel.skin; visible: panel.chat.selected.length > 0; text:"已选 " + panel.chat.selected.length; onClicked:panel.dispatch({type:"selection_menu"}) }
                ActionButton { skin: panel.skin; visible: panel.chat.can_go_back; text:"返回"; onClicked:panel.dispatch({type:"go_back"}) }
                ActionButton { skin: panel.skin; visible: panel.chat.more_newer; text:"下一页"; onClicked:panel.dispatch({type:"newer"}) }
                ActionButton { skin: panel.skin; visible: panel.chat.more_newer || panel.chat.can_go_back; text:"最新"; onClicked:panel.dispatch({type:"latest"}) }
                ActionButton {
                    skin: panel.skin
                    visible: panel.chat.channel
                    text: "频道设置"
                    onClicked: confirm.open()
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            visible: !!panel.chat.pin
            enabled: panel.chat.online
            ActionButton {
                skin: panel.skin
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: 1
                text: panel.chat.pin ? panel.chat.pin.summary : ""
                onClicked: panel.dispatch({type:"locate", id:panel.chat.active, message:panel.chat.pin.message})
            }
            ActionButton {
                skin: panel.skin
                text: "取消置顶消息"
                visible: !!panel.chat.pin && panel.chat.pin.can_unpin
                onClicked: panel.dispatch({type:"unpin", message:panel.chat.pin.message})
            }
        }
        ActionButton {
            skin: panel.skin
            Layout.alignment: Qt.AlignHCenter
            visible: panel.chat.more_history
            text: "加载更早的消息"
            onClicked: panel.dispatch({type: "history"})
        }
        ListView {
            id: messages
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            // 直接替换数组会重建列表，回执变化时也会跳回顶部。
            readonly property var rows: panel.chat.sending.length ? panel.chat.messages.concat(panel.chat.sending) : panel.chat.messages
            model: rows.length
            ScrollBar.vertical: ScrollBar {}
            property bool followLatest: true
            property real offset: 0
            property string lastMessage
            onMovementStarted: followLatest = false
            onMovementEnded: followLatest = atYEnd
            onRowsChanged: {
                const last = rows.length ? rows[rows.length - 1].id : ""
                if (followLatest && last !== lastMessage)
                    Qt.callLater(scrollToLatest)
                else if (last !== lastMessage)
                    Qt.callLater(restorePosition)
                lastMessage = last
            }
            function restorePosition() {
                forceLayout()
                contentY = originY + offset
            }
            function scrollToLatest() {
                forceLayout()
                positionViewAtEnd()
                const last = itemAtIndex(count - 1)
                if (last && !atYEnd)
                    contentY = Math.max(originY, last.y + last.height - height)
            }
            onHeightChanged: if (count && followLatest && panel.chat.more_history) Qt.callLater(scrollToLatest)
            delegate: Item {
                id: message
                required property int index
                readonly property var modelData: messages.rows[index]
                objectName: modelData.id
                readonly property var metrics: panel.skin.metrics.message
                readonly property int inset: metrics.side_margin + metrics.avatar_skip
                width: messages.width
                height: bubble.y + bubble.height + metrics.margin_bottom
                Rectangle {
                    id: day
                    visible: textMarker.length > 0
                    readonly property string textMarker: message.modelData.id === panel.chat.first_unread ? "未读消息" : message.modelData.day
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: message.metrics.date_margin_top
                    width: dateText.implicitWidth + 20
                    height: message.metrics.date_height
                    radius: height / 2
                    color: panel.skin.colors.day_pill
                    Label {
                        id: dateText
                        anchors.centerIn: parent
                        text: day.textMarker
                        textFormat: Text.PlainText
                        font.pixelSize: panel.skin.metrics.font.meta
                        font.bold: true
                        color: panel.skin.colors.text_secondary
                    }
                }
                Avatar {
                    visible: message.modelData.show_avatar
                    skin: panel.skin
                    textSize: 13
                    dataItem: message.modelData
                    edge: message.metrics.avatar
                    x: message.modelData.mine ? parent.width - width - message.metrics.side_margin : message.metrics.side_margin
                    anchors.bottom: bubble.bottom
                }
                Rectangle {
                    id: bubble
                    border.width: panel.chat.selected.includes(message.modelData.id) ? 2 : 0
                    border.color: panel.skin.colors.accent
                    TapHandler {
                        acceptedButtons: Qt.RightButton
                        onTapped: panel.dispatch({type:"message_menu",message:message.modelData.id})
                    }
                    TapHandler {
                        acceptedModifiers: Qt.ControlModifier
                        onTapped: panel.dispatch({type:"select_message",message:message.modelData.id,extend:false})
                    }
                    TapHandler {
                        acceptedModifiers: Qt.ShiftModifier
                        onTapped: panel.dispatch({type:"select_message",message:message.modelData.id,extend:true})
                    }
                    readonly property var metrics: message.metrics
                    readonly property int stampSpace: stamp.implicitWidth + metrics.time_gap
                    x: message.modelData.mine ? parent.width - width - message.inset : message.inset
                    y: (day.visible ? day.y + day.height + metrics.date_margin_bottom : 0)
                       + (message.modelData.attached ? metrics.margin_top_attached : metrics.margin_top)
                    width: Math.min(metrics.max_width, message.width - 2 * message.inset,
                                    Math.max(meta.implicitWidth, picture.visible ? picture.width : 0, body.implicitWidth + stampSpace) + 2 * metrics.padding_horizontal)
                    height: Math.max(message.modelData.show_avatar ? metrics.avatar : 0,
                                     body.y + body.height + metrics.padding_vertical)
                    color: message.modelData.mine ? panel.skin.colors.bubble_out : panel.skin.colors.bubble_in
                    // Qt 6.7 起可逐角设置半径，旧版接续气泡使用统一小圆角。
                    readonly property bool separateCorners: "topLeftRadius" in bubble
                    radius: !separateCorners && message.modelData.attached ? metrics.attached_radius : metrics.radius
                    Binding {
                        target: bubble.separateCorners ? bubble : null
                        property: message.modelData.mine ? "topRightRadius" : "topLeftRadius"
                        value: message.modelData.attached ? bubble.metrics.attached_radius : bubble.radius
                    }
                    Binding {
                        target: bubble.separateCorners ? bubble : null
                        property: message.modelData.mine ? "bottomRightRadius" : "bottomLeftRadius"
                        value: message.modelData.show_avatar ? bubble.radius : bubble.metrics.attached_radius
                    }
                    Shape {
                        id: tail
                        visible: message.modelData.show_avatar
                        width: bubble.metrics.tail_width + 4
                        height: bubble.metrics.tail_height
                        x: message.modelData.mine ? bubble.width - 4.5 : 3.5 - width
                        y: bubble.height - height - 0.5
                        transform: Scale {
                            origin.x: tail.width / 2
                            xScale: message.modelData.mine ? -1 : 1
                        }
                        ShapePath {
                            fillColor: bubble.color
                            strokeWidth: -1
                            startX: tail.width
                            startY: 0
                            PathCubic {
                                control1X: tail.width - 2.5; control1Y: tail.height - 4.5
                                control2X: tail.width - 4.5; control2Y: tail.height - 1.5
                                x: 0; y: tail.height
                            }
                            PathCubic {
                                control1X: tail.width - 5.5; control1Y: tail.height + 0.3
                                control2X: tail.width - 3; control2Y: tail.height - 0.3
                                x: tail.width; y: tail.height - 2
                            }
                        }
                    }
                    Label {
                        id: meta
                        FontMetrics { id: senderMetrics; font: meta.font }
                        height: Math.round(senderMetrics.height)
                        x: bubble.metrics.padding_horizontal
                        y: bubble.metrics.padding_vertical
                        width: parent.width - 2 * bubble.metrics.padding_horizontal
                        text: (message.modelData.reply_to !== "0" ? "↩ 查看引用  " : "") + message.modelData.heading
                        TapHandler {
                            enabled: message.modelData.reply_to !== "0"
                            onTapped: panel.dispatch({type:"locate",id:panel.active,message:message.modelData.reply_to})
                        }
                        visible: text.length > 0
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        font.bold: true
                        color: panel.skin.colors.message_sender
                    }
                    Rectangle {
                        id: picture
                        visible: message.modelData.picture !== null
                        x: bubble.metrics.padding_horizontal
                        y: meta.visible ? meta.y + meta.height + bubble.metrics.name_gap : bubble.metrics.padding_vertical
                        width: Math.min(240, message.width - 2 * message.inset - 2 * bubble.metrics.padding_horizontal)
                        height: width * 3 / 4
                        radius: 4
                        color: panel.skin.colors.subtle
                        Accessible.role: Accessible.Button
                        Accessible.name: "查看图片"
                        Image {
                            anchors.fill: parent
                            source: message.modelData.picture === "" ? panel.picture(message.modelData.id) : ""
                        }
                        Label {
                            anchors.centerIn: parent
                            text: message.modelData.picture || ""
                            font.pixelSize: panel.skin.metrics.font.meta
                            color: panel.skin.colors.text_secondary
                        }
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                        TapHandler {
                            acceptedModifiers: Qt.NoModifier
                            onTapped: panel.dispatch({type:"open_picture", message:message.modelData.id})
                        }
                    }
                    TextEdit {
                        id: body
                        TapHandler {
                            acceptedModifiers: Qt.NoModifier
                            onDoubleTapped: {
                                if (panel.dispatch({type:"quick_reply", message:message.modelData.id}))
                                    composer.forceActiveFocus()
                            }
                        }
                        x: bubble.metrics.padding_horizontal
                        y: picture.visible ? picture.y + picture.height + bubble.metrics.name_gap
                           : meta.visible ? meta.y + meta.height + bubble.metrics.name_gap : bubble.metrics.padding_vertical
                        width: parent.width - 2 * bubble.metrics.padding_horizontal - bubble.stampSpace
                        readOnly: true
                        selectByMouse: true
                        color: panel.skin.colors.text
                        font.pixelSize: panel.skin.metrics.font.body
                        text: panel.formatted(message.modelData.rich.runs)
                        textFormat: TextEdit.RichText
                        wrapMode: TextEdit.Wrap
                        onLinkActivated: link => panel.dispatch({
                            type: "review_link", id: message.modelData.id, index: Number(link)
                        })
                    }
                    Row {
                        id: stamp
                        anchors.right: parent.right
                        anchors.rightMargin: bubble.metrics.padding_horizontal
                        anchors.bottom: body.bottom
                        spacing: 3
                        Label {
                            id: timestamp
                            visible: text.length > 0
                            text: [message.modelData.activity, message.modelData.time].filter(Boolean).join("  ")
                            font.pixelSize: panel.skin.metrics.font.small
                            color: panel.skin.colors.message_muted
                        }
                        Shape {
                            id: receipt
                            readonly property bool read: message.modelData.receipt === "read"
                            visible: !!message.modelData.receipt
                            width: 17
                            height: 10
                            anchors.verticalCenter: timestamp.verticalCenter
                            Accessible.role: Accessible.Graphic
                            Accessible.name: read ? "已读" : "已发送"
                            ShapePath {
                                fillColor: "transparent"
                                strokeColor: receipt.read ? panel.skin.colors.read : panel.skin.colors.message_muted
                                strokeWidth: 1.4
                                capStyle: ShapePath.RoundCap
                                joinStyle: ShapePath.RoundJoin
                                PathSvg {
                                    path: receipt.read ? "M0 5l3 3 5-6 M5 5l3 3 5-6" : "M5 5l3 3 5-6"
                                }
                            }
                        }
                    }
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            visible: panel.chat.writable && panel.chat.reply_preview.length > 0
            Label {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: panel.chat.reply_preview
                textFormat: Text.PlainText
                elide: Text.ElideRight
                color: panel.skin.colors.text_secondary
            }
            ActionButton {
                skin: panel.skin
                text: "取消回复"
                onClicked: {
                    panel.dispatch({type:"reply_to", message:"0"})
                    composer.forceActiveFocus()
                }
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 58
            color: panel.skin.colors.panel
            Label {
                visible: !panel.chat.writable
                anchors.centerIn: parent
                text: panel.chat.read_only_hint
                textFormat: Text.PlainText
                color: panel.skin.colors.text_secondary
            }
            RowLayout {
                visible: panel.chat.writable
                anchors.fill: parent
                anchors.leftMargin: 14
                anchors.rightMargin: 14
                spacing: 10
                ScrollView {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 42
                    clip: true
                    TextArea {
                        id: composer
                        persistentSelection: true
                        property bool syncing: false
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        selectByMouse: true
                        padding: 10
                        font.pixelSize: panel.skin.metrics.font.body
                        color: panel.skin.colors.text
                        placeholderTextColor: panel.skin.colors.text_secondary
                        selectionColor: panel.skin.colors.link
                        placeholderText: panel.chat.control_enter ? "输入消息，Ctrl+Enter 发送" : "输入消息，Enter 发送"
                        background: Rectangle {
                            radius: panel.skin.metrics.radius.medium
                            color: panel.skin.colors.surface
                            border.width: composer.activeFocus ? 2 : 1
                            border.color: composer.activeFocus ? panel.skin.colors.focus : panel.skin.colors.input_border
                        }
                        onTextChanged: {
                            if (!syncing) panel.dispatch({type: "edit", id: panel.active, text: text})
                        }
                        Keys.onPressed: event => {
                            if (event.key === Qt.Key_Up && !event.modifiers && !inputMethodComposing && !text.length) {
                                event.accepted = true
                                if (!event.isAutoRepeat) panel.dispatch({type:"edit_last"})
                            }
                            if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                                && !inputMethodComposing
                                && !(event.modifiers & (Qt.ShiftModifier | Qt.AltModifier | Qt.MetaModifier))
                                && (!panel.chat.control_enter || (event.modifiers & Qt.ControlModifier))) {
                                event.accepted = true
                                if (!event.isAutoRepeat) panel.send()
                            }
                        }
                    }
                }
                ActionButton {skin:panel.skin; text:"MD"; primary:panel.chat.markdown; onClicked:panel.dispatch({type:"markdown"})}
                ActionButton {skin:panel.skin; text:"☺"; Accessible.name:"插入表情"; onClicked:panel.dispatch({type:"insert",mention:false,start:composer.selectionStart,end:composer.selectionEnd})}
                ActionButton {skin:panel.skin; text:"@"; Accessible.name:"提醒群成员"; onClicked:panel.dispatch({type:"insert",mention:true,start:composer.selectionStart,end:composer.selectionEnd})}
                ActionButton {skin:panel.skin; text:"＋"; Accessible.name:"文件与语音"; onClicked:panel.dispatch({type:"attach"})}
                ActionButton {
                    skin: panel.skin
                    primary: true
                    text: "发送"
                    enabled: panel.chat.writable && composer.text.trim().length > 0
                    onClicked: panel.send()
                }
            }
        }
    }

    Dialog {
        id: confirm
        anchors.centerIn: parent
        modal: true
        title: panel.chat.owner ? "删除当前频道？" : "退订当前频道？"
        contentItem: Label {
            text: panel.chat.title
            textFormat: Text.PlainText
            elide: Text.ElideRight
        }
        width: 360
        footer: DialogButtonBox {
            ActionButton { skin: panel.skin; text: "取消"; DialogButtonBox.buttonRole: DialogButtonBox.RejectRole }
            ActionButton {
                skin: panel.skin
                text: panel.chat.owner ? "确认删除" : "确认退订"
                destructive: true
                DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            }
        }
        onAccepted: panel.dispatch({type: panel.chat.owner ? "delete_channel" : "unsubscribe"})
    }
}
