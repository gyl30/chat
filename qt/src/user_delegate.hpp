#ifndef CHAT_QT_SRC_USER_DELEGATE_HPP
#define CHAT_QT_SRC_USER_DELEGATE_HPP

#include <QStyledItemDelegate>
#include <functional>

class user_delegate : public QStyledItemDelegate
{
    Q_OBJECT
   public:
    enum class layout
    {
        kCompact,
        kMember,
        kPicker
    };
    static constexpr int kBadgeRole = Qt::UserRole + 20;
    static constexpr int kChosenRole = Qt::UserRole + 21;
    static constexpr int kMenuRole = Qt::UserRole + 22;
    explicit user_delegate(QObject* parent = nullptr, std::function<QString(QModelIndex const&)> status = {}, layout mode = layout::kCompact);
    void paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const override;
    QSize sizeHint(QStyleOptionViewItem const& option, QModelIndex const& index) const override;
    bool editorEvent(QEvent* event, QAbstractItemModel* model, QStyleOptionViewItem const& option, QModelIndex const& index) override;

   private:
    std::function<QString(QModelIndex const&)> status_;
    layout mode_;

   signals:
    void avatar_clicked(QModelIndex index);
    void body_clicked(QModelIndex index);
    void menu_requested(QModelIndex index, QPoint anchor);
};

#endif
