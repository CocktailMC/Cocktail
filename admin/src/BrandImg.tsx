import { BRAND } from './brandIcons'

type BrandImgProps = {
  src: string
  alt: string
  className?: string
  height?: number
}

export function BrandImg({ src, alt, className, height = 18 }: BrandImgProps) {
  return (
    <img
      src={src}
      alt={alt}
      className={className ?? 'brand-img'}
      height={height}
      width={height}
      loading="lazy"
      decoding="async"
      referrerPolicy="no-referrer"
      onError={(e) => {

        const el = e.currentTarget
        if (el.dataset.fallback === '1') return
        el.dataset.fallback = '1'
        el.src = BRAND.linux
      }}
    />
  )
}
