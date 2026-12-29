-- v4：TVBox 配置支持本地上传
--
-- 用户在「数据源管理」里直接选择本地 JSON 配置文件，配置文本内嵌进数据库，
-- 不再需要远程 URL；name 用于在列表里展示上传的文件名。
-- remote 条目这两列保持默认空值，行为与旧版一致。

ALTER TABLE tvbox_configs ADD COLUMN name TEXT NOT NULL DEFAULT '';
ALTER TABLE tvbox_configs ADD COLUMN data TEXT NOT NULL DEFAULT '';
