-- Seed one editable, conservative sync profile for first-run pairing.
-- Existing installations that already have at least one profile are left unchanged.
INSERT INTO sync_profiles (
    id,
    name,
    include_rules_json,
    exclude_rules_json,
    sensitive_rules_json,
    delete_policy,
    symlink_policy,
    line_ending_policy,
    permission_policy,
    pre_hooks_json,
    post_hooks_json,
    created_at,
    updated_at,
    version
)
SELECT
    '00000000-0000-4000-8000-000000000001',
    'Safe default',
    '[]',
    '["node_modules/**","dist/**","build/**","target/**"]',
    '[".env",".env.*","*.pem","*.key","id_rsa","id_ed25519"]',
    'never',
    'skip',
    'preserve',
    'preserve',
    '[]',
    '[]',
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    1
WHERE NOT EXISTS (SELECT 1 FROM sync_profiles);
