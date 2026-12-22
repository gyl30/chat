#ifndef CHAT_QT_SRC_EMPTY_STATE_HPP
#define CHAT_QT_SRC_EMPTY_STATE_HPP

#include <QWidget>

class QLabel;
class QHBoxLayout;
class QPushButton;
class loading_indicator;

class empty_state final : public QWidget
{
   public:
    explicit empty_state(QWidget& viewport, QString name = {});
    void set_message(QString const& text = {}, QStringView icon = {}, QString const& hint = {}, bool actions = false);
    void set_loading(QString const& text);
    QPushButton* add_action(QString const& text, QString const& name);

   private:
    bool eventFilter(QObject* watched, QEvent* event) override;
    void refresh_icon();
    void place_actions();

    QLabel* icon_;
    QLabel* text_;
    QLabel* hint_;
    QWidget* slot_;
    QWidget* actions_;
    loading_indicator* loading_;
    QHBoxLayout* action_row_;
    QString glyph_;
};

#endif
