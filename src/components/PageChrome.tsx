import type { ReactNode } from "react";

type Props = {
  /** Page title row (panel-head / page-head) — stays fixed while body scrolls. */
  header: ReactNode;
  children: ReactNode;
  /** Root surface class, usually `panel` or `stack`. */
  className?: string;
  /** Extra class on the scrollable body. */
  bodyClassName?: string;
};

/**
 * Shared page chrome: fixed header + independently scrolling body.
 * Lives inside AppShell `.main` (sidebar scrolls separately).
 */
export function PageChrome({
  header,
  children,
  className,
  bodyClassName,
}: Props) {
  const root = ["page-chrome", className].filter(Boolean).join(" ");
  const body = ["page-chrome-body", bodyClassName].filter(Boolean).join(" ");
  return (
    <div className={root}>
      <div className="page-chrome-header">{header}</div>
      <div className={body}>{children}</div>
    </div>
  );
}
