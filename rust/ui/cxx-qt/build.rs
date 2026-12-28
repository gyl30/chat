use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    let ui = QmlModule::new("Chat.Desktop").qml_files([
        "Main.qml",
        "Header.qml",
        "WorkspaceTitle.qml",
        "Avatar.qml",
        "ActionButton.qml",
        "Field.qml",
        "Login.qml",
        "Conversation.qml",
        "Channels.qml",
        "ToolPanel.qml",
    ]);
    let mut builder = CxxQtBuilder::new_qml_module(ui);
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let qmake = std::env::var_os("QMAKE").unwrap_or_else(|| "qmake6".into());
        let query = |key| {
            let output = std::process::Command::new(&qmake)
                .args(["-query", key])
                .output()
                .ok()?;
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        if std::env::var_os("QMAKE").is_some() {
            let libs = query("QT_INSTALL_LIBS").expect("无法查询 Qt 动态库目录");
            println!("cargo:rustc-link-arg=-Wl,-rpath,{libs}");
        }
        if let (Some(headers), Some(version)) = (query("QT_INSTALL_HEADERS"), query("QT_VERSION")) {
            let headers = std::path::Path::new(&headers);
            let module_dir = |module: &str| headers.join(module).join(&version);
            let native_activation = module_dir("QtWaylandClient")
                .join("QtWaylandClient/private/qwaylandwindow_p.h")
                .is_file()
                && module_dir("QtWaylandGlobal")
                    .join("QtWaylandGlobal/private/qtwaylandglobal-config_p.h")
                    .is_file();
            if native_activation {
                builder = builder.qt_module("WaylandClient");
            }
            // SAFETY: 只添加同一套 Qt SDK 的头文件路径，不改变生成器的 ABI 或编译选项。
            builder = unsafe {
                builder.cc_builder(|cc| {
                    for module in ["QtGui", "QtCore"] {
                        cc.include(module_dir(module));
                    }
                    if native_activation {
                        cc.include(module_dir("QtGui").join("QtGui"))
                            .include(module_dir("QtWaylandClient"))
                            .include(module_dir("QtWaylandGlobal"));
                    }
                })
            };
        }
    }
    builder.qrc("sidebar.qrc").file("src/bridge.rs").build();
}
