type Props = {
  className?: string
}

/**
 * Cocktail 版本徽章（蓝点 + 蓝座 + 绿 7），来自品牌 SVG。
 * 与横向字标组合成 hero 的主视觉。
 */
export default function VersionBadge({
  className = 'about-version-badge',
}: Props) {
  return (
    <svg
      className={className}
      viewBox="0 0 180 120"
      role="img"
      aria-label="Cocktail 版本徽章"
      xmlns="http://www.w3.org/2000/svg"
    >
      <circle cx="56" cy="48" r="24" fill="#38BDF8" />
      <rect x="32" y="76" width="50" height="18" rx="9" fill="#0284C7" />
      <polygon
        points="96,24 150,24 122,94 98,94 122,44 96,44"
        fill="#4ADE80"
      />
    </svg>
  )
}
