import { cn } from "@/lib/utils";
import { site } from "@/config/site";

/** Neutral mark: three connected nodes. */
export function LogoMark({ size = 28, className }: { size?: number; className?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      aria-hidden="true"
      className={cn("logo-mark", className)}
    >
      <rect width="32" height="32" rx="8" style={{ fill: "var(--foreground)" }} />
      <g style={{ stroke: "var(--background)" }} strokeWidth="2.2" strokeLinecap="round">
        <path d="M10 11h12M10 11l6 10M22 11l-6 10" />
      </g>
      <g style={{ fill: "var(--background)" }}>
        <circle cx="10" cy="11" r="3" />
        <circle cx="22" cy="11" r="3" />
        <circle cx="16" cy="21" r="3" />
      </g>
    </svg>
  );
}

export function Logo({ className, showName = true }: { className?: string; showName?: boolean }) {
  return (
    <span className={cn("logo", className)}>
      <LogoMark />
      {showName && <span className="logo-name nav-label">{site.name}</span>}
    </span>
  );
}
