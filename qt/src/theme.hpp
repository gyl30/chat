#ifndef CHAT_QT_SRC_THEME_HPP
#define CHAT_QT_SRC_THEME_HPP

#include <QFont>
#include <QHBoxLayout>
#include <QLabel>
#include <QSize>
#include <QString>

#include "theme_metrics.hpp"

class QWidget;
class QDialog;
class QHBoxLayout;
class QLineEdit;

class feedback_label final : public QLabel
{
    Q_OBJECT
   public:
    explicit feedback_label(QWidget* parent = nullptr);
    void show_error(QString message);
    void show_status(QString message);

   private:
    void mark_error(bool error);

    QObject notification_;
};

QString chat_style_sheet();
QFont chat_font(QFont base, int pixel_size, bool semibold = false);
QWidget* popup_title_bar(QDialog& dialog);
void set_dialog_title(QLabel& label, QString const& text);
void add_title(QHBoxLayout& row, QLabel& title);
void insert_before_title(QHBoxLayout& row, QLabel& title, QWidget& widget);
void arrange_title_row(QHBoxLayout& row, QLabel& title, QWidget& close, QSizePolicy::Policy left_policy);
QLabel* dialog_title(QDialog& dialog, QString title);
void round_window(QWidget& window, int radius);
void round_popups();
void dock_popup(QDialog& dialog);
QHBoxLayout* frame_dialog(QDialog& dialog, bool resizable = true);
int list_dialog_height(QWidget const& anchor);
void style_search_field(QLineEdit& field);
QString prompt_text(QWidget* parent, QString const& title, QString const& label, QString const& initial, bool& accepted, bool multiline = false);
bool confirm_action(
    QWidget* parent, QString const& title, QString const& text, QString const& action, QString const& cancel = QStringLiteral("取消"));

#endif
