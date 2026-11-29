-- Declarative repository-boundary rules used by the diff planner.
-- These remain data-only glob rules; generated content and commands belong to
-- the controlled workflow/transform registry, not to file selection.
ALTER TABLE sync_profiles ADD COLUMN required_rules_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE sync_profiles ADD COLUMN preserved_rules_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE sync_profiles ADD COLUMN forbidden_rules_json TEXT NOT NULL DEFAULT '[]';
