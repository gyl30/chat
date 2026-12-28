import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Rectangle {
    id: panel
    required property var skin
    required property var chat
    required property var dispatch
    color: panel.skin.colors.panel
    radius: panel.skin.metrics.radius.dialog
    implicitWidth: 408
    implicitHeight: form.implicitHeight + 72

    property bool registering: false
    property string loginName

    function login() {
        if (!chat.connecting)
            dispatch({type: "login", server: server.text, username: username.text,
                      password: password.text, confirmation: registering ? confirmation.text : null})
    }

    ColumnLayout {
        id: form
        enabled: !panel.chat.connecting
        anchors.fill: parent
        anchors.margins: 36
        spacing: 8
        Label { text: "Chat"; color: panel.skin.colors.link; font.pixelSize: 32; font.bold: true }
        Label { text: panel.registering ? "注册" : "登录"; font.pixelSize: panel.skin.metrics.font.large; font.bold: true }
        Label { text: "服务器"; font.pixelSize: panel.skin.metrics.font.meta; color: panel.skin.colors.text_secondary }
        Field {
            id: server
            skin: panel.skin
            Layout.fillWidth: true
            placeholderText: "服务器地址"
            Component.onCompleted: text = panel.chat.server
        }
        RowLayout {
            Label { text: "账号"; font.pixelSize: panel.skin.metrics.font.meta; color: panel.skin.colors.text_secondary }
            ComboBox {
                visible: !panel.registering && count > 0
                Layout.fillWidth: true
                model: panel.chat.recent_accounts
                displayText: "最近账号"
                onActivated: {
                    username.text = currentText
                    password.clear()
                    password.forceActiveFocus()
                }
            }
        }
        Field {
            id: username
            skin: panel.skin
            Layout.fillWidth: true
            placeholderText: "请输入账号"
            Component.onCompleted: {
                text = panel.chat.username
                username.forceActiveFocus()
            }
            onAccepted: password.forceActiveFocus()
        }
        Label { text: "密码"; font.pixelSize: panel.skin.metrics.font.meta; color: panel.skin.colors.text_secondary }
        Field {
            id: password
            skin: panel.skin
            Layout.fillWidth: true
            placeholderText: "请输入密码"
            echoMode: TextInput.Password
            onAccepted: panel.registering ? confirmation.forceActiveFocus() : panel.login()
        }
        Field {
            id: confirmation
            skin: panel.skin
            visible: panel.registering
            Layout.fillWidth: true
            placeholderText: "确认密码"
            echoMode: TextInput.Password
            onAccepted: panel.login()
        }
        Label { visible: !panel.registering; text: "已保存会话时，可留空密码直接登录"; color: panel.skin.colors.text_secondary; font.pixelSize: panel.skin.metrics.font.meta }
        RowLayout {
            spacing: 10
            ActionButton {
                skin: panel.skin
                Layout.fillWidth: true
                text: panel.chat.connecting ? "连接中…" : panel.registering ? "创建账号" : "登录"
                primary: true
                onClicked: panel.login()
            }
            ActionButton {
                skin: panel.skin
                text: panel.registering ? "返回登录" : "注册"
                onClicked: {
                    if (!panel.registering)
                        panel.loginName = username.text
                    panel.registering = !panel.registering
                    username.text = panel.registering ? "" : panel.loginName
                    password.clear()
                    confirmation.clear()
                    username.forceActiveFocus()
                    panel.dispatch({type:"dismiss"})
                }
            }
        }
    }
}
