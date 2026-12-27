PRAGMA foreign_keys = ON;

-- Bandeja de sesión persistente entre cierres y respaldos
CREATE TABLE IF NOT EXISTS tray_items (
  file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  position INTEGER NOT NULL DEFAULT 0,
  added_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS tray_items_pos ON tray_items(position);

PRAGMA user_version = 4;
