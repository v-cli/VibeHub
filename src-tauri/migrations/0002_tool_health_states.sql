-- Preserve the Tool Registry's security-relevant states instead of collapsing
-- untrusted and incompatible executables into a generic degraded value.
ALTER TABLE tool_installations RENAME TO tool_installations_v1;

CREATE TABLE tool_installations (
    id TEXT PRIMARY KEY NOT NULL,
    tool_name TEXT NOT NULL,
    executable_path TEXT NOT NULL,
    version TEXT,
    protocol_version TEXT,
    capabilities_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(capabilities_json)),
    health_status TEXT NOT NULL CHECK (health_status IN ('unknown', 'healthy', 'missing', 'untrusted', 'legacy', 'incompatible', 'error')),
    last_checked_at TEXT NOT NULL,
    UNIQUE (tool_name, executable_path)
) STRICT;

INSERT INTO tool_installations(
    id, tool_name, executable_path, version, protocol_version,
    capabilities_json, health_status, last_checked_at
)
SELECT
    id, tool_name, executable_path, version, protocol_version,
    capabilities_json,
    CASE health_status
        WHEN 'degraded' THEN 'error'
        WHEN 'unavailable' THEN 'missing'
        ELSE health_status
    END,
    last_checked_at
FROM tool_installations_v1;

DROP TABLE tool_installations_v1;
