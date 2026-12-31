#include "theme.hpp"
#include "bundle_dialog.hpp"
#include "attachment_dialog.hpp"
#include "download_tasks.hpp"
#include "file_presentation.hpp"
#include "keyboard_focus.hpp"
#include "theme_manager.hpp"
#include <QToolButton>
#include "chat_widget.hpp"
#include "client_bridge.hpp"
#include "message_markdown.hpp"
#include "message_clipboard.hpp"
#include "toast.hpp"
#include "message_links.hpp"
#include "sdk_conversion.hpp"
#include "voice_presentation.hpp"
#include <QApplication>
#include <QAbstractTextDocumentLayout>
#include <QClipboard>
#include <QDateTime>
#include <QDesktopServices>
#include <QDialog>
#include <QImageReader>
#include <QLabel>
#include <QMenu>
#include <QPainter>
#include <QScrollBar>
#include <QPushButton>
#include <QScrollArea>
#include <QTextBrowser>
#include <QVBoxLayout>

namespace
{
class snapshot_body final : public QTextBrowser
{
   public:
    message_clipboard code_copies_{*this};

   protected:
    void paintEvent(QPaintEvent* event) override
    {
        QTextBrowser::paintEvent(event);
        if (auto* doc = dynamic_cast<message_markdown*>(document()))
        {
            QPainter painter(viewport());
            painter.translate(-horizontalScrollBar()->value(), -verticalScrollBar()->value());
            doc->draw_quote_guides(painter);
            code_copies_.paint(painter, *doc);
        }
    }
};

class snapshot_file_row final : public QPushButton
{
   public:
    snapshot_file_row(download_tasks& downloads, download_source source, QString name, std::optional<qint64> size, bool image, QWidget* parent)
        : QPushButton(std::move(name), parent), downloads_(downloads), source_(std::move(source)), size_(size), image_(image)
    {
        setObjectName(QStringLiteral("snapshotAttachment"));
        setToolTip(text());
        setAutoDefault(false);
        setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Fixed);
        refresh_thumbnail();
        connect(&downloads,
                &download_tasks::changed,
                this,
                [this](QList<download_source> const& sources)
                {
                    if (sources.isEmpty() || sources.contains(source_))
                    {
                        refresh_thumbnail();
                        update();
                    }
                });
        connect(&theme_manager::instance(), &theme_manager::changed, this, qOverload<>(&QWidget::update));
    }

    QPixmap thumbnail() const { return thumbnail_; }
    QSize sizeHint() const override { return {0, chat_theme::metrics().list.file_row_height + 8 + thumbnail_.height()}; }
    QSize minimumSizeHint() const override { return sizeHint(); }

   protected:
    void paintEvent(QPaintEvent*) override
    {
        auto transfer = downloads_.transfer(source_);
        auto details = size_ ? file_size(*size_) : QString{};
        if (!transfer.status.isEmpty())
        {
            details = details.isEmpty() ? transfer.status : details + QStringLiteral(" · ") + transfer.status;
        }
        if (image_ && transfer.action == file_action::kDownload)
        {
            transfer.action = file_action::kNone;
        }
        QPainter painter(this);
        if (underMouse() || hasFocus())
        {
            painter.fillRect(rect(), themed(isDown() ? "selected" : "canvas_hover"));
        }
        auto const content = rect().adjusted(6, 4, -6, -4);
        if (!thumbnail_.isNull())
        {
            painter.drawPixmap(content.topLeft(), thumbnail_);
        }
        paint_file_row(painter, content.adjusted(0, thumbnail_.height(), 0, 0), font(), text(), details, transfer, image_ ? u"image" : u"file");
        if (keyboard_focused(*this))
        {
            painter.setPen(themed("focus"));
            painter.drawRect(rect().adjusted(0, 0, -1, -1));
        }
    }

   private:
    void refresh_thumbnail()
    {
        if (!image_)
        {
            return;
        }
        auto path = downloads_.saved_file(source_);
        if (path == thumbnail_path_)
        {
            return;
        }
        thumbnail_path_ = std::move(path);
        thumbnail_ = {};
        if (!thumbnail_path_.isEmpty())
        {
            QImageReader reader(thumbnail_path_);
            reader.setAutoTransform(true);
            if (auto const size = reader.size(); size.isValid() && qint64(size.width()) * size.height() <= 16 * 1024 * 1024)
            {
                reader.setScaledSize(size.scaled(QSize(200, 100), Qt::KeepAspectRatio));
                thumbnail_ = QPixmap::fromImage(reader.read());
            }
        }
        updateGeometry();
    }

    download_tasks& downloads_;
    download_source source_;
    std::optional<qint64> size_;
    bool image_;
    QString thumbnail_path_;
    QPixmap thumbnail_;
};

void show_image(client_bridge& client, QDialog& dialog, qint64 room, qint64 message, qint64 position, QString const& name, QPixmap thumbnail)
{
    attachment_dialog preview(client.downloads(), room, message, name, true, &dialog, std::move(thumbnail), position);
    QObject::connect(&dialog, &QDialog::finished, &preview, &QDialog::reject);
    QObject::connect(&preview,
                     &attachment_dialog::save_requested,
                     &preview,
                     [&](qint64, qint64, QString path) { client.get_attachment(room, message, name, path, position); });
    QObject::connect(&client, &client_bridge::attachment_received, &preview, &attachment_dialog::download_finished);
    quint64 image_query = 0;
    QObject::connect(&client,
                     &client_bridge::bundle_image_received,
                     &preview,
                     [&](quint64 request, qint64 id, qint64 received_position, QByteArray bytes, QString error)
                     {
                         if (request == image_query && id == message && received_position == position)
                         {
                             preview.set_data(room, message, std::move(bytes), error);
                         }
                     });
    image_query = client.get_message_image(room, message, position);
    preview.exec();
}

void append_entry(QVBoxLayout& stream,
                  chat::forwarded_item const& item,
                  QDialog& dialog,
                  toast& feedback,
                  client_bridge& client,
                  qint64 room,
                  qint64 message)
{
    auto* entry = new QWidget;
    entry->setObjectName(QStringLiteral("bundleEntry"));
    auto* layout = new QVBoxLayout(entry);
    layout->setContentsMargins(chat_theme::metrics().profile.bundle_margins);
    layout->setSpacing(chat_theme::metrics().profile.bundle_spacing);
    auto* heading = new QHBoxLayout;
    auto* author = new QLabel(QString::fromStdString(item.author));
    author->setTextFormat(Qt::PlainText);
    author->setObjectName(QStringLiteral("snapshotAuthor"));
    auto* date = new QLabel(QDateTime::fromMSecsSinceEpoch(item.created).toString("yyyy-MM-dd hh:mm"));
    date->setObjectName(QStringLiteral("snapshotTime"));
    heading->addWidget(author, 1);
    heading->addWidget(date);
    layout->addLayout(heading);
    auto const source = QString::fromStdString(item.body);
    if (!item.filename.empty())
    {
        auto const name = to_attachment_name(item.filename);
        bool const image = item.media_type.starts_with("image/");
        download_source const source{room, message, item.position};
        auto& downloads = client.downloads();
        auto* file = new snapshot_file_row(downloads, source, item.voice ? voice_label(item.voice->duration_ms) : name, item.size, image, entry);
        layout->addWidget(file);
        QObject::connect(file,
                         &QPushButton::clicked,
                         &dialog,
                         [&, file, source, name, image]
                         {
                             auto const action = downloads.transfer(source).action;
                             if (image && action != file_action::kCancel && action != file_action::kResume)
                             {
                                 show_image(client, dialog, source.conversation, source.message, source.item, name, file->thumbnail());
                             }
                             else if (!downloads.activate(source, &dialog))
                             {
                                 downloads.save(source, name, &dialog);
                             }
                         });
        file->setContextMenuPolicy(Qt::CustomContextMenu);
        QObject::connect(file,
                         &QWidget::customContextMenuRequested,
                         &dialog,
                         [&, file, source, name](QPoint position)
                         {
                             QMenu menu(file);
                             QObject::connect(&dialog, &QDialog::finished, &menu, &QMenu::close);
                             auto* save = menu.addAction(QStringLiteral("另存为"));
                             downloads.add_actions(menu, source);
                             if (menu.exec(file->mapToGlobal(position)) == save)
                             {
                                 downloads.save(source, name, &dialog);
                             }
                         });
        if (!item.caption.empty())
        {
            auto* caption = new QLabel(QString::fromStdString(item.caption), entry);
            caption->setObjectName(QStringLiteral("snapshotCaption"));
            caption->setTextFormat(Qt::PlainText);
            caption->setWordWrap(true);
            caption->setTextInteractionFlags(Qt::TextSelectableByMouse);
            layout->addWidget(caption);
        }
    }
    else
    {
        auto* body = new snapshot_body;
        body->setObjectName(QStringLiteral("snapshotBody"));
        body->setOpenLinks(false);
        body->setFrameShape(QFrame::NoFrame);
        body->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        body->setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        if (item.markdown)
        {
            auto* doc = new message_markdown(source, body->font(), dialog.width() - 64, {});
            doc->setParent(body);
            body->setDocument(doc);
        }
        else
        {
            body->setPlainText(source);
            QTextCursor cursor(body->document());
            for (auto const& range : message_links(source))
            {
                cursor.setPosition(range.start);
                cursor.setPosition(range.start + range.length, QTextCursor::KeepAnchor);
                cursor.mergeCharFormat(range.format);
            }
        }
        body->document()->setDocumentMargin(0);
        auto size_to_content = [body](QSizeF size) { body->setFixedHeight(qCeil(size.height()) + 2); };
        QObject::connect(body->document()->documentLayout(), &QAbstractTextDocumentLayout::documentSizeChanged, body, size_to_content);
        size_to_content(body->document()->size());
        QObject::connect(body,
                         &QTextBrowser::anchorClicked,
                         body,
                         [body, &feedback](QUrl const& url)
                         {
                             if (auto* doc = dynamic_cast<message_markdown*>(body->document()))
                             {
                                 auto code = doc->code_for_link(url);
                                 if (code.frame >= 0)
                                 {
                                     body->code_copies_.copy(code, feedback);
                                     return;
                                 }
                             }
                             auto allowed = http_message_url(url.toString(QUrl::FullyEncoded));
                             if (!allowed.isEmpty())
                             {
                                 QDesktopServices::openUrl(allowed);
                             }
                         });
        body->setContextMenuPolicy(Qt::CustomContextMenu);
        QObject::connect(body,
                         &QWidget::customContextMenuRequested,
                         body,
                         [body, source, &dialog, &feedback](QPoint point)
                         {
                             QMenu menu(body);
                             QObject::connect(&dialog, &QDialog::finished, &menu, &QMenu::close);
                             auto selected = body->textCursor().selectedText();
                             auto* selection = selected.isEmpty() ? nullptr : menu.addAction(QStringLiteral("复制选中文字"));
                             menu.addAction(QStringLiteral("复制原文"));
                             auto* doc = dynamic_cast<message_markdown*>(body->document());
                             auto code = doc ? doc->code_at(point) : message_code{};
                             menu.addSeparator();
                             auto* block = code.frame < 0 ? nullptr : menu.addAction(QStringLiteral("复制代码"));
                             auto const url = http_message_url(body->anchorAt(point));
                             auto* open_link = url.isEmpty() ? nullptr : menu.addAction(QStringLiteral("打开链接"));
                             auto* copy_link = url.isEmpty() ? nullptr : menu.addAction(QStringLiteral("复制链接"));
                             auto* action = menu.exec(body->viewport()->mapToGlobal(point));
                             if (!action)
                             {
                                 return;
                             }
                             if (action == open_link)
                             {
                                 QDesktopServices::openUrl(url);
                             }
                             else if (action == block)
                             {
                                 body->code_copies_.copy(code, feedback);
                             }
                             else
                             {
                                 QApplication::clipboard()->setText(action == copy_link   ? url.toString(QUrl::FullyEncoded)
                                                                    : action == selection ? selected
                                                                                          : source);
                             }
                         });
        layout->addWidget(body);
    }
    stream.addWidget(entry);
}
}

void show_bundle(client_bridge& client, chat_widget& chat, qint64 room, qint64 message, QWidget* parent)
{
    QDialog dialog(parent);
    dialog.setWindowTitle(QStringLiteral("聊天记录"));
    dialog.resize(chat_theme::metrics().dialog.wide_width, 540);
    auto* layout = new QVBoxLayout(&dialog);
    frame_dialog(dialog);
    toast feedback(dialog);
    auto* scroller = new QScrollArea;
    scroller->setWidgetResizable(true);
    scroller->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    scroller->setFrameShape(QFrame::NoFrame);
    auto* contents = new QWidget;
    auto* stream = new QVBoxLayout(contents);
    stream->setContentsMargins(chat_theme::metrics().profile.bundle_stream_margins);
    stream->setAlignment(Qt::AlignTop);
    scroller->setWidget(contents);
    layout->addWidget(scroller);
    auto* more = new QPushButton(QStringLiteral("加载更多"));
    more->hide();
    layout->addWidget(more);
    qint64 cursor = 0;
    quint64 query = 0;
    QObject::connect(more,
                     &QPushButton::clicked,
                     &dialog,
                     [&]
                     {
                         more->setEnabled(false);
                         query = client.get_bundle(room, message, cursor);
                     });
    QObject::connect(scroller->verticalScrollBar(),
                     &QScrollBar::valueChanged,
                     &dialog,
                     [&](int value)
                     {
                         if (value > 0 && value == scroller->verticalScrollBar()->maximum() && cursor != 0 && query == 0)
                         {
                             more->click();
                         }
                     });
    QObject::connect(&client,
                     &client_bridge::bundle_received,
                     &dialog,
                     [&](quint64 request, qint64 conversation, qint64 id, chat::forwarded_page page, QString error)
                     {
                         if (request != query || conversation != room || id != message)
                         {
                             return;
                         }
                         query = 0;
                         if (!error.isEmpty())
                         {
                             scroller->hide();
                             auto* failure = new QLabel(error);
                             failure->setTextFormat(Qt::PlainText);
                             layout->addWidget(failure);
                             more->hide();
                             return;
                         }
                         for (auto const& item : page.items)
                         {
                             append_entry(*stream, item, dialog, feedback, client, room, message);
                         }
                         cursor = page.next;
                         more->setVisible(cursor != 0);
                         more->setEnabled(cursor != 0);
                     });
    QObject::connect(&chat,
                     &chat_widget::history_discarded,
                     &dialog,
                     [&](qint64 id, qint64 through)
                     {
                         if (id == room && message <= through)
                         {
                             dialog.reject();
                         }
                     });
    QObject::connect(&client,
                     &client_bridge::conversation_changed,
                     &dialog,
                     [&](qint64 id, bool removed)
                     {
                         if (id == room && removed)
                         {
                             dialog.reject();
                         }
                     });
    QObject::connect(&client,
                     &client_bridge::message_updated,
                     &dialog,
                     [&](qint64 id, message_data m, QString)
                     {
                         if (id == room && m.id == message && m.deleted)
                         {
                             dialog.reject();
                         }
                     });
    QObject::connect(&client, &client_bridge::disconnected, &dialog, &QDialog::reject);
    query = client.get_bundle(room, message, 0);
    dialog.exec();
}
