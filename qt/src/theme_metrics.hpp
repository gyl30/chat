#ifndef CHAT_QT_SRC_THEME_METRICS_HPP
#define CHAT_QT_SRC_THEME_METRICS_HPP

#include <QByteArray>
#include <QFont>
#include <QJsonObject>
#include <QMargins>
#include <QSize>
#include <QString>
#include <QStringList>

struct window_metrics
{
    int resize_border = 0;
    int radius = 0;
    int login_width = 0;
    int login_height = 0;
    int chat_min_width = 0;
    int chat_min_height = 0;
    int chat_width = 0;
    int chat_height = 0;
    QSize login_size() const { return {login_width, login_height}; }
    QSize chat_min_size() const { return {chat_min_width, chat_min_height}; }
    QSize chat_size() const { return {chat_width, chat_height}; }
};

struct radius_metrics
{
    int small = 0;
    int medium = 0;
    int large = 0;
    int menu = 0;
    int popup = 0;
    int dialog = 0;
    int scroll_handle = 0;
    int radio = 0;
    int remove_button = 0;
    int status_pill = 0;
    int request_pill = 0;
    int pill = 0;
    int round_button = 0;
    int group_badge = 0;
    int intro_icon = 0;
    int row_avatar = 0;
    int login_avatar = 0;
    int avatar_percent = 0;
    int avatar_frame = 0;
    int setting_tile = 0;
};

struct font_metrics
{
    QStringList families;
    QString emoji_family;
    int small = 0;
    int meta = 0;
    int body = 0;
    int title = 0;
    int large = 0;
    int display = 0;
    int emoji = 0;
};

struct weight_metrics
{
    QFont::Weight regular = QFont::Normal;
    QFont::Weight semibold = QFont::DemiBold;
};

struct title_bar_metrics
{
    bool show_title = false;
    bool center_title = false;
    bool close_left = false;
    bool controls_left = false;
    int height = 0;
    int button_width = 0;
    int icon = 0;
    QMargins margins;
};

struct auth_metrics
{
    int padding = 0;
    int spacing = 0;
    int avatar = 0;
    int avatar_gap = 0;
    int server_button = 0;
    int form_spacing = 0;
    int control = 0;
};

struct dialog_metrics
{
    int padding = 0;
    int spacing = 0;
    int narrow_width = 0;
    int medium_width = 0;
    int wide_width = 0;
    int list_min_height = 0;
    int list_max_height = 0;
    QMargins title_margins;
    int close_button = 0;
    QMargins list_margins;
    QMargins list_footer_margins;
    int list_footer_spacing = 0;
    QMargins intro_margins;
    int intro_spacing = 0;
    int intro_circle = 0;
    int intro_icon = 0;
    QMargins empty_margins;
    int empty_spacing = 0;
    int empty_action_gap = 0;
    int empty_glyph = 0;
    int loading_arc = 0;
    int loading_stroke = 0;
    int loading_gap = 0;
    int loading_margin = 0;
    bool toggle_checkbox = false;
    int toggle_width = 0;
    int toggle_height = 0;
    int checkbox = 0;
};

struct control_metrics
{
    int input = 0;
    int button = 0;
};

struct popup_metrics
{
    int margin = 0;
    int shadow_blur = 0;
    int shadow_offset = 0;
    int menu_shadow_blur = 0;
    int menu_shadow_offset = 0;
    QMargins toast_margins;
    int toast_max_width = 0;
};

struct sidebar_metrics
{
    int width = 0;
    QMargins header_margins;
    int header_spacing = 0;
    int menu_button = 0;
    int add_button = 0;
    QMargins search_margins;
    QMargins search_scope_margins;
    QMargins list_search_margins;
    QMargins status_margins;
    QMargins contacts_status_margins;
    int request_spacing = 0;
    int request_column_spacing = 0;

    int header_height() const { return header_margins.top() + menu_button + header_margins.bottom(); }
};

struct conversation_metrics
{
    int row_height = 0;
    int avatar = 0;
    int left = 0;
    int right = 0;
    int text_left = 0;
    int name_top = 0;
    int preview_top = 0;
    int unread_height = 0;
    int unread_padding = 0;
    int unread_gap = 0;
    int section_gap = 0;
    int status_icon = 0;
    int avatar_top() const { return (row_height - avatar) / 2; }
};

struct list_metrics
{
    int user_row_height = 0;
    int member_row_height = 0;
    int group_row_height = 0;
    int group_avatar = 0;
    int file_row_height = 0;
    int menu_button = 0;
    QMargins request_margins;
    int request_spacing = 0;
    int request_text_spacing = 0;
    int request_avatar = 0;
    QMargins join_requests_margins;
    QMargins join_requests_heading_margins;
    int sessions_placeholder_height = 0;
};

struct drawer_metrics
{
    QMargins margins;
    QMargins identity_margins;
    int identity_spacing = 0;
    int avatar = 0;
    int divider_gap = 0;
    int row_height = 0;
    QMargins row_margins;
    int row_spacing = 0;
};

struct chat_metrics
{
    int header_spacing = 0;
    int title_button = 0;
    int title_icon = 0;
    int search_button = 0;
    QMargins pinned_margins;
    QMargins status_margins;
    int selection_button = 0;
    int pattern_tile = 0;
    int scroll_overlay_width = 0;
    int navigator_inset = 0;
};

struct message_metrics
{
    int max_width = 0;
    int avatar = 0;
    int avatar_skip = 0;
    int side_margin = 0;
    int padding_horizontal = 0;
    int padding_vertical = 0;
    int margin_top = 0;
    int margin_top_attached = 0;
    int margin_bottom = 0;
    int radius = 0;
    int attached_radius = 0;
    int tail_width = 0;
    int tail_height = 0;
    int time_gap = 0;
    int name_gap = 0;
    int date_height = 0;
    int date_margin_top = 0;
    int date_margin_bottom = 0;
    int quote_indent = 0;
};

struct icon_metrics
{
    int toolbar = 0;
    int action = 0;
    int menu = 0;
    QSize toolbar_size() const { return {toolbar, toolbar}; }
    QSize action_size() const { return {action, action}; }
};

struct compose_metrics
{
    int button_width = 0;
    int button_height = 0;
    int field_min_height = 0;
    QMargins reply_margins;
    int reply_icon = 0;
    int reply_button = 0;
    QMargins rows_margins;
    int rows_spacing = 0;
    int field_spacing = 0;
    int input_spacing = 0;
    QMargins images_margins;
    int images_spacing = 0;
    int thumbnail = 0;
    int remove_button = 0;
    int remove_icon = 0;
    int attachment_tool_spacing = 0;
    int attachment_tool_icon = 0;
    int edit_min_height = 0;
};

struct emoji_metrics
{
    QMargins margins;
    int spacing = 0;
    int tab_spacing = 0;
    int tab_height = 0;
    int button = 0;
    int grid_spacing = 0;
};

struct poll_metrics
{
    int handle = 0;
    QMargins question_margins;
    int edit_padding = 0;
    QMargins option_margins;
    QMargins form_margins;
    int section_gap = 0;
    int setting_gap = 0;
    QMargins feedback_margins;
    QMargins actions_margins;
    int actions_spacing = 0;
    QMargins solution_margins;
    QMargins solution_line_margins;
    int solution_line_spacing = 0;
    int correct_width = 0;
    int remove_icon = 0;
    int add_badge = 0;
    QMargins results_bar_margins;
    int results_bar_spacing = 0;
    int results_nav_button = 0;
    int results_nav_icon = 0;
    QMargins results_column_margins;
    QMargins results_heading_margins;
    QMargins results_status_margins;
    int voter_avatar = 0;
    int voter_gap = 0;
    QMargins results_option_margins;
    QMargins results_option_line_margins;
    QMargins results_rows_margins;
    int results_side_min_width = 0;
    int results_side_max_width = 0;
    int bar_height = 0;
    int bar_min_width = 0;
    int bar_right = 0;
    int bar_gap = 0;
    int answer_left = 0;
    int radio = 0;
};

struct setting_metrics
{
    QMargins row_margins;
    int row_spacing = 0;
    int text_spacing = 0;
    int tile = 0;
    int glyph = 0;
    QMargins page_margins;
    int page_spacing = 0;
    int min_width = 0;
    int min_height = 0;
    QMargins header_margins;
    int header_spacing = 0;
    int header_button = 0;
    int account_min_height = 0;
    QMargins identity_margins;
    int identity_spacing = 0;
    int account_avatar = 0;
    int identity_text_spacing = 0;
    int home_gap = 0;
    int background_preview_width = 0;
    int background_preview_height = 0;
};

struct profile_metrics
{
    int avatar = 0;
    QMargins margins;
    QMargins body_margins;
    int body_spacing = 0;
    QMargins header_margins;
    int header_spacing = 0;
    int actions_spacing = 0;
    QMargins info_margins;
    int info_spacing = 0;
    int label_spacing = 0;
    int copy_button = 0;
    QMargins shared_margins;
    QMargins decision_margins;
    int decision_spacing = 0;
    int decision_button_min_width = 0;
    int action_icon = 0;
    int action_height = 0;
    int action_inset = 0;
    int action_text_column = 0;
    QMargins add_contact_margins;
    QMargins bundle_margins;
    int bundle_spacing = 0;
    QMargins bundle_stream_margins;
};

struct group_metrics
{
    int min_width = 0;
    int min_height = 0;
    QMargins margins;
    int header_button = 0;
    int title_height = 0;
    QMargins identity_margins;
    int identity_spacing = 0;
    int quick_spacing = 0;
    QMargins overview_margins;
    int overview_spacing = 0;
    QMargins details_margins;
    int details_spacing = 0;
    int announcement_max_height = 0;
    int announcement_edit_height = 0;
    int create_identity_spacing = 0;
    int create_top_gap = 0;
    int create_list_min_height = 0;
    int create_badge = 0;
};

struct theme_metrics
{
    window_metrics window;
    radius_metrics radius;
    font_metrics font;
    weight_metrics weight;
    title_bar_metrics title_bar;
    auth_metrics auth;
    dialog_metrics dialog;
    control_metrics control;
    popup_metrics popup;
    sidebar_metrics sidebar;
    conversation_metrics conversation;
    list_metrics list;
    drawer_metrics drawer;
    chat_metrics chat;
    message_metrics message;
    icon_metrics icon;
    compose_metrics compose;
    emoji_metrics emoji;
    poll_metrics poll;
    setting_metrics setting;
    profile_metrics profile;
    group_metrics group;
    int auth_card_width() const { return window.login_width - 2 * window.resize_border; }
};

bool parse_metrics(QByteArray const& json, theme_metrics& metrics, QString& error);
bool override_metrics(QJsonObject const& overrides, theme_metrics& metrics, QString& error);
void expand_metrics(QString& text, theme_metrics const& metrics);

namespace chat_theme
{
theme_metrics const& metrics();
}

#endif
