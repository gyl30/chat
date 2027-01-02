INSERT INTO agent_snapshots(key_id,seen,tasks)
SELECT k.id,unixepoch(),?2
FROM channel_publish_keys k JOIN bots b ON b.user_id=k.owner AND b.conversation_id=k.conversation
WHERE k.id=?1 AND b.can_receive
  AND json_array_length(?2)<=128
  AND json_array_length(?2)=(SELECT count(DISTINCT value->>'id') FROM json_each(?2)
    WHERE value->>'id'>0 AND length(value->>'session') BETWEEN 1 AND 64
      AND instr(value->>'session',char(0))=0 AND value->>'session' NOT GLOB '*[^A-Za-z0-9_-]*'
      AND value->>'phase' IN ('PendingApproval','Approved','Queued','Running','Paused','WaitingReply',
                              'Completed','Failed','TimedOut','Cancelled','Rejected'))
ON CONFLICT(key_id) DO UPDATE SET seen=excluded.seen,tasks=excluded.tasks
