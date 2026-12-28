pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: panel
    required property var skin
    required property var chat
    required property var dispatch
    property bool creating: false
    signal closed()

    function search() {
        dispatch({type: "discover", query: query.text})
    }

    function create() {
        if (dispatch({type: "create", title: title.text}))
            title.clear()
    }

    onVisibleChanged: {
        creating = false
        if (visible && chat.user !== "0")
            search()
    }
    onChatChanged: {
        if (chat.user === "0") {
            query.clear()
            title.clear()
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 22
        spacing: 16
        RowLayout {
            Label { Layout.fillWidth: true; text: "发现频道"; font.pixelSize: panel.skin.metrics.font.display; font.bold: true }
            ActionButton { skin: panel.skin; text: "返回会话"; onClicked: panel.closed() }
        }
        RowLayout {
            Field {
                id: query
                skin: panel.skin
                Layout.fillWidth: true
                placeholderText: "搜索公开频道"
                onAccepted: panel.search()
            }
            ActionButton { skin: panel.skin; primary: true; text: "搜索"; onClicked: panel.search() }
            ActionButton {
                skin: panel.skin
                text: panel.creating ? "收起" : "创建频道"
                onClicked: {
                    panel.creating = !panel.creating
                    if (panel.creating)
                        title.forceActiveFocus()
                }
            }
        }
        RowLayout {
            visible: panel.creating
            Field {
                id: title
                skin: panel.skin
                Layout.fillWidth: true
                placeholderText: "新频道名称"
                onAccepted: panel.create()
            }
            ActionButton { skin: panel.skin; text: "创建"; onClicked: panel.create() }
        }
        ListView {
            id: channels
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: panel.chat.channels
            spacing: 8
            clip: true
            ScrollBar.vertical: ScrollBar {}
            delegate: Rectangle {
                id: channel
                required property var modelData
                width: channels.width - 14
                height: 76
                color: panel.skin.colors.surface
                radius: panel.skin.metrics.radius.large
                RowLayout {
                    anchors.fill: parent
                    anchors.margins: 14
                    ColumnLayout {
                        Label {
                            Layout.fillWidth: true
                            text: channel.modelData.title
                            textFormat: Text.PlainText
                            font.bold: true
                            elide: Text.ElideRight
                        }
                        Label {
                            Layout.fillWidth: true
                            text: channel.modelData.detail
                            textFormat: Text.PlainText
                            color: panel.skin.colors.text_secondary
                            font.pixelSize: panel.skin.metrics.font.meta
                            elide: Text.ElideRight
                        }
                    }
                    ActionButton {
                        skin: panel.skin
                        text: channel.modelData.subscribed ? "打开" : "订阅"
                        primary: !channel.modelData.subscribed
                        onClicked: {
                            const subscribed = channel.modelData.subscribed
                            if (panel.dispatch({type: subscribed ? "open" : "subscribe", id: channel.modelData.id}) && subscribed)
                                panel.closed()
                        }
                    }
                }
            }
            footer: ActionButton {
                skin: panel.skin
                visible: panel.chat.more_channels
                text: "加载更多频道"
                onClicked: panel.dispatch({type: "more_channels"})
            }
        }
    }
}
