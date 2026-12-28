pub(super) fn localized(message: &str) -> Option<&'static str> {
    Some(match message {
        "Server error" => "服务器出错，请稍后重试",
        "Server busy" => "服务器繁忙，请稍后重试",
        "Authentication required" => "登录状态已失效，请重新登录",
        "Login session no longer valid" => "登录状态已失效，请重新登录",
        "No saved login session" => "没有可恢复的登录，请输入密码",
        "Password service is busy" => "密码服务繁忙，请稍后重试",
        "Current password is incorrect" => "当前密码不正确",
        "Account deleted" => "对方账号已注销",
        "Already authenticated" => "当前连接已登录",
        "Username already exists" => "用户名已被占用",
        "User not found" => "用户不存在",
        "User unavailable" => "用户不存在",
        "Conversation unavailable" => "会话不可用",
        "Message unavailable" => "消息不存在或已被删除",
        "Poll unavailable" => "投票不存在或已被删除",
        "Poll closed" => "投票已结束",
        "Folder or conversation unavailable" => "会话分组或会话已不存在，请刷新后重试",
        "Group speech is muted" => "群聊禁言，解除后可手动重试",
        "Blocked by peer" => "对方已拒收你的消息",
        "Peer blocked" => "你已拉黑对方，取消拉黑后才能发送消息",
        "Communication not allowed" => "你们还不是好友，无法发送",
        "Contact or group unavailable" => "好友或分组已变更，请检查名称并重试",
        "Contact required" => "需要先成为好友",
        "Already friends" => "你们已经是好友",
        "Incoming friend request not found" => "好友申请已失效",
        "Conflicting friend requests" => "好友申请状态已变化，请刷新后重试",
        "Group unavailable" => "群聊不可用",
        "Group permission denied" => "没有执行此操作的群权限",
        "Member unavailable" => "该成员已不在群中",
        "Invite unavailable" => "无效的邀请码",
        "Too many invite attempts" => "邀请码尝试次数过多，请 10 分钟后再试",
        "Invitees must be your contacts" => "只能邀请自己的好友",
        "At most three administrators are allowed" => "最多只能设置三名管理员",
        "The owner cannot be an administrator" => "群主不能设为管理员",
        "The owner cannot leave without transferring ownership" => "群主需先转让群主身份才能退出",
        "Avatar unavailable" => "头像不可用",
        "Avatar upload in progress" => "头像正在上传，请稍候",
        "Avatar upload unavailable" => "头像上传失败，请重试",
        "Avatar upload unavailable or incomplete" => "头像上传失败，请重试",
        "Attachment unavailable" => "文件不存在或已被删除",
        "Upload paused" => "上传已暂停",
        "Upload unavailable" => "上传任务不可用、已过期或属于其他设备",
        "Abort pending" => "分片取消尚未完成，请稍后重试",
        "Could not initiate multipart upload" => "无法建立分片上传，请稍后继续",
        "Could not list multipart parts" => "无法核对已上传分片，请稍后继续",
        "Multipart completion failed" => "附件尚未发布，请稍后继续",
        "Part size or ETag mismatch" => "分片校验失败，请重新上传该分片",
        "Attachment upload incomplete" => "文件上传失败，请重试",
        "Connection closed" => "连接已断开",
        "Connection already open" => "连接已建立",
        "Parse error" => "请求无效，请升级客户端",
        "Invalid Request" => "请求无效，请升级客户端",
        "Method not found" => "服务器不支持此操作，请升级客户端",
        "Invalid params" => "请求参数无效",
        "Request exceeds 64 KiB" => "内容过长，请缩短后重试",
        "Use leave_group to leave; ownership must be transferred to another administrator" => {
            "请使用退出群聊，群主需先将群转让给其他管理员"
        }
        "Channel permission denied" => "没有执行此操作的频道权限",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdk_server_messages_have_the_same_translation() {
        let sdk = include_str!("../../../../client/include/chat/error_text.hpp");
        let mut checked = 0;
        for line in sdk.lines() {
            let Some(pair) = line
                .trim()
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix("},"))
            else {
                continue;
            };
            let [message, translation]: [String; 2] =
                serde_json::from_str(&format!("[{pair}]")).unwrap();
            assert_eq!(localized(&message), Some(translation.as_str()), "{message}");
            checked += 1;
        }
        assert!(checked > 0);
    }
}
