import asyncio
from contextlib import asynccontextmanager
from pathlib import Path
import tempfile

from Xlib import X, display, protocol
from dbus_next import PropertyAccess, Variant
from dbus_next.aio import MessageBus
from dbus_next.service import ServiceInterface, dbus_property, method, signal

from desktop import until

WATCHER = "org.kde.StatusNotifierWatcher"
NOTIFICATIONS = "org.freedesktop.Notifications"


class Watcher(ServiceInterface):
    def __init__(self):
        super().__init__(WATCHER)
        self.item = None

    @method()
    def RegisterStatusNotifierItem(self, name: 's'):
        self.item = name

    @dbus_property(access=PropertyAccess.READ)
    def IsStatusNotifierHostRegistered(self) -> 'b':
        return True


class Notifications(ServiceInterface):
    def __init__(self):
        super().__init__(NOTIFICATIONS)
        self.alerts = []

    @method()
    def Notify(self, app: 's', replaces: 'u', icon: 's', title: 's', body: 's',
               actions: 'as', hints: 'a{sv}', timeout: 'i') -> 'u':
        self.alerts.append((body, actions))
        return len(self.alerts)

    @method()
    def CloseNotification(self, identifier: 'u'):
        self.NotificationClosed(identifier, 3)

    @signal()
    def ActivationToken(self, identifier, token) -> 'us':
        return [identifier, token]

    @signal()
    def ActionInvoked(self, identifier, action) -> 'us':
        return [identifier, action]

    @signal()
    def NotificationClosed(self, identifier, reason) -> 'uu':
        return [identifier, reason]


def request_close(win):
    connection = display.Display()
    try:
        window = connection.create_resource_object('window', int(win))
        window.send_event(protocol.event.ClientMessage(
            window=window, client_type=connection.intern_atom("WM_PROTOCOLS"),
            data=(32, [connection.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0]),
        ))
        connection.sync()
    finally:
        connection.close()


class Desktop:
    def __init__(self, bus, address):
        self.bus = bus
        self.address = address
        self.watcher = Watcher()
        self.notifications = Notifications()

    def configure(self, env):
        env.pop("CHAT_DISABLE_DESKTOP_NOTIFICATIONS", None)
        env.pop("CHAT_DISABLE_SYSTEM_TRAY", None)
        env["DBUS_SESSION_BUS_ADDRESS"] = self.address
        qt = Path(env["XDG_CONFIG_HOME"]) / "chat"
        qt.mkdir(exist_ok=True)
        (qt / "chat_qt.conf").write_text("[window]\nclose_behavior=tray\n")
        config = Path(env["XDG_CONFIG_HOME"]) / "chat-rust"
        config.mkdir(exist_ok=True)
        (config / "close-to-tray.json").write_text("true")

    async def interface(self, path, interface):
        name = self.watcher.item
        node = await self.bus.introspect(name, path)
        return self.bus.get_proxy_object(name, path, node).get_interface(interface)

    async def check(self, window, proc, writer, reader, group):
        await until(lambda: self.watcher.item, "没有注册系统托盘")
        tray = await self.interface("/StatusNotifierItem", "org.kde.StatusNotifierItem")
        menu = await self.interface("/MenuBar", "com.canonical.dbusmenu")
        _, layout = await menu.call_get_layout(0, 1, ["label"])
        actions = {v.value[1]["label"].value: v.value[0] for v in layout[2]}
        assert "显示 Chat" in actions and "退出 Chat" in actions

        async def hide():
            await asyncio.sleep(0.7)
            request_close(window())
            await until(lambda: not window(), "关闭后仍然可见")

        await hide()
        await tray.call_activate(0, 0)
        await until(window, "托盘点击未恢复窗口")
        await hide()
        await writer.ok("send_message", conversation=group, client_id=4321, text="后台消息")
        await asyncio.sleep(1)
        rows = await reader.conversations()
        assert next(r["unread"] for r in rows if r["id"] == group) == 1, "隐藏窗口上报了已读"
        await until(lambda: self.notifications.alerts, "没有收到后台通知")
        assert self.notifications.alerts[-1][0] == "后台消息"
        assert "default" in self.notifications.alerts[-1][1]
        rows = await reader.conversations()
        assert next(r["unread"] for r in rows if r["id"] == group) == 1
        self.notifications.ActivationToken(len(self.notifications.alerts), "synthetic-token")
        self.notifications.ActionInvoked(len(self.notifications.alerts), "unrelated")
        self.notifications.ActionInvoked(999, "default")
        await asyncio.sleep(0.7)
        assert not window(), "收到令牌、其他操作或未知通知时误唤回"
        self.notifications.ActionInvoked(len(self.notifications.alerts), "default")
        await until(window, "通知点击未唤回")
        await hide()
        await self.bus.release_name(WATCHER)
        await until(window, "托盘消失后窗口不可见")
        await self.bus.request_name(WATCHER)
        await menu.call_event(actions["退出 Chat"], "clicked", Variant("i", 0), 0)
        assert await asyncio.wait_for(proc.wait(), 6) == 0


@asynccontextmanager
async def private_desktop():
    with tempfile.NamedTemporaryFile() as config:
        config.write(b"""<busconfig>
            <type>session</type><listen>unix:tmpdir=/tmp</listen>
            <policy context="default">
                <allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>
            </policy>
        </busconfig>""")
        config.flush()
        daemon = await asyncio.create_subprocess_exec(
            "dbus-daemon", "--config-file=" + config.name, "--nofork", "--print-address=1",
            stdout=asyncio.subprocess.PIPE,
        )
        address = (await daemon.stdout.readline()).decode().strip()
    try:
        assert address.startswith("unix:")
        bus = await MessageBus(bus_address=address).connect()
        try:
            desktop = Desktop(bus, address)
            bus.export("/StatusNotifierWatcher", desktop.watcher)
            bus.export("/org/freedesktop/Notifications", desktop.notifications)
            await bus.request_name(WATCHER)
            await bus.request_name(NOTIFICATIONS)
            yield desktop
        finally:
            bus.disconnect()
            await bus.wait_for_disconnect()
    finally:
        daemon.terminate()
        await daemon.wait()
