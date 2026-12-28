#ifndef CHAT_QT_SRC_SETTING_ROW_HPP
#define CHAT_QT_SRC_SETTING_ROW_HPP

#include <QColor>
#include <QWidget>

class QLabel;
class toggle_switch;

class setting_row final : public QWidget
{
    Q_OBJECT

   public:
    setting_row(QStringView icon, QColor tile, QString const& title, QString const& about, QWidget* parent = nullptr);

    toggle_switch& toggle() const { return *toggle_; }

   protected:
    void mouseReleaseEvent(QMouseEvent* event) override;
    void changeEvent(QEvent* event) override;

   private:
    void paint_tile();

    QString icon_name_;
    QColor tile_;
    QLabel* icon_ = nullptr;
    toggle_switch* toggle_ = nullptr;
};

#endif
