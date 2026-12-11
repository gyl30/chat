#ifndef CHAT_QT_SRC_EMOJI_PANEL_HPP
#define CHAT_QT_SRC_EMOJI_PANEL_HPP

#include <QFrame>
#include <QStringList>

class QGridLayout;
class QToolButton;

class emoji_panel : public QFrame
{
    Q_OBJECT

   public:
    explicit emoji_panel(QWidget* parent);

   signals:
    void chosen(QString emoji);

   private:
    void show_category(int index);
    void remember(QString const& emoji);

    QGridLayout* grid_ = nullptr;
    QWidget* grid_host_ = nullptr;
    QList<QToolButton*> tabs_;
    QStringList recent_;
};

#endif
