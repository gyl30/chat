#include "theme.hpp"
#include <utility>

#include <QApplication>
#include <QFile>
#include <QFileInfo>
#include <QMessageBox>
#include <QString>
#include <QTimer>

#include "icons.hpp"
#include "main_window.hpp"
#include "microphone_input.hpp"
#include "theme_manager.hpp"
#include "ui_scale.hpp"

int main(int argc, char* argv[])
{
    auto const ready = qEnvironmentVariable("CHAT_UPDATE_READY");
    if (!ready.isNull())
    {
        qunsetenv("CHAT_UPDATE_READY");
    }
    QApplication::setOrganizationName(QStringLiteral("chat"));
    QApplication::setApplicationName(QStringLiteral("chat_qt"));
    ui_scale::apply_saved_before_application();
    QApplication application(argc, argv);
    QApplication::setWindowIcon(app_icon());
#if defined(Q_OS_LINUX)
    QApplication::setDesktopFileName(QStringLiteral("io.github.gyl30.Chat"));
#endif
    round_popups();
    auto& themes = theme_manager::instance();
    themes.load_settings();
    if (!themes.valid())
    {
        QMessageBox error(QMessageBox::Critical, QStringLiteral("无法加载主题"), themes.last_error(), QMessageBox::Ok);
        frame_dialog(error, false);
        error.exec();
        return 1;
    }

    QString server_url;
    if (argc > 1)
    {
        server_url = QString::fromLocal8Bit(argv[1]);
    }

    main_window window(std::move(server_url), microphone_input);
    window.show();
    auto report_theme_error = [&window](QString const& message)
    {
        auto* error = new QMessageBox(QMessageBox::Warning,
                                      QStringLiteral("主题文件错误"),
                                      message + QStringLiteral("\n应用继续使用完整的有效主题。"),
                                      QMessageBox::Ok,
                                      &window);
        frame_dialog(*error, false);
        error->setAttribute(Qt::WA_DeleteOnClose);
        error->open();
    };
    QObject::connect(&themes, &theme_manager::load_failed, &window, report_theme_error);
    if (!themes.last_error().isEmpty())
    {
        report_theme_error(themes.last_error());
    }
    else if (QFileInfo const path(ready); path.isAbsolute() && path.fileName() == QStringLiteral("ready"))
    {
        QTimer::singleShot(0, &window, [ready] {
            QFile marker(ready);
            static_cast<void>(marker.open(QIODevice::WriteOnly | QIODevice::NewOnly));
        });
    }
    return application.exec();
}
