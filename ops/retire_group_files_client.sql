PRAGMA foreign_keys = ON;
BEGIN IMMEDIATE;

DELETE FROM tasks
WHERE (user,client) IN (SELECT user,client FROM group_file_tasks);
DROP TABLE group_file_tasks;

COMMIT;
