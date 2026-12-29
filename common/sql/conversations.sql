WITH page AS (
    SELECT own.pinned,c.activity,c.id
    FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id
    WHERE own.user_id=?1 AND (?5 OR own.hidden_at IS NULL OR c.activity>own.hidden_at)
      AND (c.kind IN ('group','channel') OR EXISTS(SELECT 1 FROM users peer WHERE peer.id=
              CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
              AND (peer.deleted_at IS NOT NULL OR EXISTS(SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=peer.id))))
      AND (own.pinned,c.activity,c.id)<(?2,?3,?4)
    ORDER BY own.pinned DESC,c.activity DESC,c.id DESC LIMIT 51
), visible AS (
    SELECT * FROM page ORDER BY pinned DESC,activity DESC,id DESC LIMIT 50
)
SELECT concat(
    '{"folders":',(SELECT json_group_array(json_object('id',id,'name',name)) FROM
        (SELECT id,name FROM conversation_folders WHERE owner_id=?1 AND (SELECT count(*) FROM page)<=50 ORDER BY position,id)),
    ',"conversations":[',(SELECT group_concat(concat(
        '{"id":',c.id,',"hidden":',iif(own.hidden_at>=c.activity,'true','false'),
        ',"join_requests":',CASE WHEN c.owner_id=?1 OR own.is_admin THEN
            (SELECT count(*) FROM group_join_requests r WHERE r.conversation_id=c.id) ELSE 0 END,
        ',"folder":',coalesce(own.folder_id,0),',"kind":"',c.kind,'","user":',coalesce(u.id,'null'),
        ',"username":',json_quote(coalesce(c.title,u.username)),
        ',"nickname":',json_quote(coalesce(u.nickname,'')),',"remark":',json_quote(coalesce(ct.remark,'')),
        ',"avatar_revision":',coalesce(u.avatar_revision,c.avatar_revision),
        ',"has_avatar":',iif(avatar.user_id IS NULL AND ga.conversation_id IS NULL,'false','true'),
        ',"activity":',c.activity,',"notification_level":',own.notification_level,',"mute_until":',own.mute_until,
        ',"marked_unread":',iif(own.unread_mark_message_id IS NULL,'false','true'),
        ',"pinned":',iif(own.pinned,'true','false'),
        ',"member_count":',(SELECT count(*) FROM conversation_members WHERE conversation_id=c.id),
        ',"announcement":',json_quote(c.announcement),',"description":',json_quote(c.description),
        ',"speech_role":',CASE WHEN c.owner_id=?1 THEN 2 WHEN own.is_admin THEN 1 ELSE 0 END,
        ',"group_muted":',iif(g.conversation_id IS NOT NULL,'true','false'),
        ',"speech_until":',coalesce(p.until,0),
        ',"server_time":',CAST(unixepoch('subsec')*1000 AS INTEGER),
        ',"join_approval":',iif(c.join_approval,'true','false'),
        ',"pinned_message":',coalesce((SELECT json_object('id',pm.id,'from',pm.sender_id,'username',pu.username,'nickname',pu.nickname,
            'text',substr(pm.body,1,160),'edited_at',pm.edited_at,'deleted',json('false'))
            FROM readable_messages pm JOIN users pu ON pu.id=pm.sender_id
            WHERE pm.id=c.pinned_message_id AND pm.conversation_id=c.id AND pm.deleted=0 AND pm.id>own.visible_after),'null'),
        ',"last":',coalesce((SELECT concat('{"id":',m.id,',"conversation":',m.conversation_id,',"from":',m.sender_id,
            ',"username":',json_quote(author.username),',"nickname":',json_quote(author.nickname),',"timestamp":',m.created_at,
            ',"text":',json_quote(m.body),',"content":"',m.content,'","mention_all":',iif(m.mention_all AND NOT m.deleted,'true','false'),
            ',"markdown":',iif(m.markdown,'true','false'),
            ',"forwarded_user":',CASE WHEN m.deleted=0 THEN coalesce(m.original_sender,0) ELSE 0 END,
            ',"forwarded_from":',json_quote(coalesce((SELECT coalesce(nullif(nickname,''),username) FROM users WHERE id=m.original_sender AND m.deleted=0),'')),
            ',"edited_at":',coalesce(m.edited_at,'null'),',"deleted":',iif(m.deleted,'true','false'),
            ',"avatar_revision":',author.avatar_revision,',"has_avatar":',iif(sender_avatar.user_id IS NULL,'false','true'),
            ',"reaction_revision":',m.reaction_revision,
            ',"reactions":',(SELECT json_group_array(json_object('emoji',emoji,'users',json(users)))
                FROM (SELECT emoji,json_group_array(user_id) AS users
                      FROM (SELECT emoji,user_id FROM message_reactions WHERE message_id=m.id
                            ORDER BY user_id)
                      GROUP BY emoji ORDER BY emoji)),
            ',"mentions":',(SELECT json_group_array(json_object('user',mentioned.id,'username',mentioned.username))
                FROM (SELECT u.id,u.username FROM message_mentions mm JOIN users u ON u.id=mm.user_id
                      WHERE mm.message_id=m.id ORDER BY mm.user_id) mentioned),
            ',"reply":',CASE WHEN r.id IS NULL THEN 'null' ELSE json_object(
                'id',r.id,'from',r.sender_id,'username',ra.username,'nickname',ra.nickname,'text',substr(r.body,1,160),'edited_at',r.edited_at,
                'deleted',json(iif(r.deleted,'true','false'))) END,
            ',"attachment":',CASE WHEN ref.message_id IS NULL THEN 'null' ELSE json_object(
                'filename',a.filename,'media_type',a.media_type,'size',a.size,'object_key',a.object_key,
                'voice',CASE WHEN a.duration_ms IS NULL THEN NULL ELSE json_object('duration_ms',a.duration_ms,'waveform',lower(hex(a.waveform))) END) END,
            ',"caption":',json_quote(CASE WHEN ref.message_id IS NOT NULL THEN m.caption END),'}')
            FROM readable_messages m JOIN users author ON author.id=m.sender_id
            LEFT JOIN readable_messages r ON r.id=m.reply_to_id AND r.id>own.visible_after
            LEFT JOIN users ra ON ra.id=r.sender_id
            LEFT JOIN user_avatars sender_avatar ON sender_avatar.user_id=author.id
            LEFT JOIN message_attachments ref ON ref.message_id=m.id AND m.deleted=0
            LEFT JOIN files a ON a.object_key=ref.object_key
            WHERE m.conversation_id=c.id AND m.id>own.visible_after ORDER BY m.id DESC LIMIT 1),'null'),
        (SELECT concat(',"unread_mention":',iif(max(m.mention_all
                OR EXISTS(SELECT 1 FROM message_mentions mm WHERE mm.message_id=m.id AND mm.user_id=?1)),'true','false'),',"unread":',count(*))
            FROM messages m WHERE m.conversation_id=c.id AND m.deleted=0
            AND m.id>max(own.last_read_message_id,own.visible_after) AND m.sender_id<>?1),'}'),',')
        FROM visible CROSS JOIN conversations c ON c.id=visible.id CROSS JOIN conversation_members own ON own.conversation_id=c.id AND own.user_id=?1
        LEFT JOIN users u ON u.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END LEFT JOIN contacts ct ON ct.owner_id=?1 AND ct.contact_id=u.id
        LEFT JOIN user_avatars avatar ON avatar.user_id=u.id
        LEFT JOIN group_avatars ga ON ga.conversation_id=c.id
        LEFT JOIN group_mutes g ON g.conversation_id=c.id
        LEFT JOIN group_member_mutes p ON p.conversation_id=c.id AND p.user_id=?1),
    '],"next":',CASE WHEN (SELECT count(*) FROM page)>50 THEN
        (SELECT json_object('pinned',json(iif(pinned,'true','false')),'activity',activity,'id',id)
         FROM visible ORDER BY pinned,activity,id LIMIT 1) ELSE 'null' END,'}')
