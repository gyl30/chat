mod bridge;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};

fn main() {
    chat_ui_core::UiScale::configure_backend("QT_SCALE_FACTOR");
    cxx_qt::init_qml_module!("Chat.Desktop");
    let mut app = QGuiApplication::new();
    QQuickStyle::set_style(&QString::from("Basic"));
    let mut engine = QQmlApplicationEngine::new();
    let _failure = engine.pin_mut().on_object_creation_failed(|_, _| {
        std::process::exit(1);
    });
    engine
        .pin_mut()
        .load(&QUrl::from("qrc:/qt/qml/Chat/Desktop/Main.qml"));
    app.pin_mut().exec();
}
