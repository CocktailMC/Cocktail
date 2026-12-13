type Props = {
  className?: string
  title?: string
}

/**
 * Cocktail 横向字标：COCKTAIL 线稿，T 为马天尼杯（奶油色杯身 + 青柠）。
 * 字母描边用 `currentColor`，深色顶栏里继承奶油色，浅色底上继承海军蓝。
 * 源文件：460×104，来自品牌 SVG。
 */
export default function Wordmark({
  className = 'brand-wordmark',
  title = 'Cocktail',
}: Props) {
  return (
    <svg
      className={className}
      viewBox="0 0 460 104"
      role="img"
      aria-label={title}
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
    >
      <polygon points="256,28 296,28 276,49" fill="#FFF9D7" />
      <g transform="translate(297, 25) rotate(22)">
        <path d="M -6.5 0 A 6.5 6.5 0 0 1 6.5 0 Z" fill="#F7E3C3" />
        <path
          d="M -7 0 A 7 7 0 0 1 7 0"
          fill="none"
          stroke="#388E24"
          strokeWidth="2"
          strokeLinecap="round"
        />
      </g>
      <g
        fill="none"
        stroke="currentColor"
        strokeWidth="4.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        <path d="M 62.7 34.3 A 25 25 0 1 0 62.7 69.7" />
        <circle cx="104" cy="52" r="25" />
        <path d="M 185.7 34.3 A 25 25 0 1 0 185.7 69.7" />
        <path d="M 204 27 L 204 77 M 236 27 L 205 54 M 214 46 L 238 77" />
        <path d="M 251 27 L 301 27 L 276 52 Z" />
        <path d="M 276 52 L 276 77 M 263 77 L 289 77" />
        <path d="M 314 77 L 336 27 L 358 77 M 322 60 L 350 60" />
        <line x1="378" y1="27" x2="378" y2="77" />
        <path d="M 400 27 L 400 77 L 432 77" />
      </g>
    </svg>
  )
}
