-- v5：采集源记录来源配置
--
-- sources 表里的条目分三类：
--   kind='cms'   手动添加的 Apple CMS 源（source_ref 为空）
--   kind='tvbox' 由 TVBox 配置（远程 JSON 或本地上传文件）解析派生出来的 type=1 源
-- source_ref 记录派生来源对应的 tvbox_configs.url，便于：
--   ① 配置删除/停用时联动清理或停用其派生源；
--   ② 前端在列表里把派生源标记为「配置」。
ALTER TABLE sources ADD COLUMN source_ref TEXT NOT NULL DEFAULT '';
