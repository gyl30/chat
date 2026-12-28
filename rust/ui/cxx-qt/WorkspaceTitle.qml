pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls

Item {
    id: strip
    required property var skin
    required property var chat
    readonly property var bar: skin.metrics.title_bar
    implicitHeight: bar.height

    Rectangle {
        anchors.fill: parent
        color: strip.skin.colors.chat_title_bar
        visible: !strip.bar.show_title
        Rectangle {
            anchors.bottom: parent.bottom
            width: parent.width
            height: 1
            color: strip.skin.colors.border
        }
    }
    Repeater {
        model: strip.bar.show_title ? strip.skin.title_strip : []
        Rectangle {
            required property int index
            required property string modelData
            y: index
            width: strip.width
            height: 1
            color: modelData
        }
    }
    Label {
        visible: strip.bar.show_title
        text: "Chat"
        font.pixelSize: strip.skin.metrics.font.title
        font.weight: Font.DemiBold
        color: strip.skin.title_ink
        x: strip.bar.center_title ? (parent.width - width) / 2 : strip.bar.margins[0]
        anchors.verticalCenter: parent.verticalCenter
    }
    Label {
        anchors.fill: parent
        anchors.rightMargin: strip.skin.metrics.message.side_margin
        horizontalAlignment: Text.AlignRight
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideLeft
        textFormat: Text.PlainText
        text: (strip.bar.show_title ? "" : strip.chat.username + " · ")
              + (strip.chat.online ? "在线" : "重连中")
        font.pixelSize: strip.skin.metrics.font.meta
        color: strip.bar.show_title ? strip.skin.title_ink : strip.skin.colors.text_secondary
    }
}
