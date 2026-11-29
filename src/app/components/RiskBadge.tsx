export type RiskLevel = "safe" | "attention" | "blocked" | "neutral";

const icons: Record<RiskLevel, string> = {
  safe: "✓",
  attention: "!",
  blocked: "⛔",
  neutral: "•",
};

/** Risk state always has an icon and readable label; color is supplementary only. */
export function RiskBadge({
  level,
  label,
}: {
  level: RiskLevel;
  label: string;
}) {
  return (
    <span className={`risk-badge risk-${level}`}>
      <span aria-hidden="true">{icons[level]}</span>
      {label}
    </span>
  );
}
