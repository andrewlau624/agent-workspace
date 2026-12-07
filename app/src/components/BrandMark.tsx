// One brand mark (monochrome, `currentColor`) or the neutral server glyph when no licensed mark exists.
import { brandFor } from "./brandMarks";
import { Glyph } from "./glyphs";
import type { IconSize } from "./ui";

export function BrandMark({ name, size = "md" }: { name: string; size?: IconSize }) {
  const brand = brandFor(name);
  if (!brand) return <Glyph kind="server" size={size} />;
  return (
    <svg className={`brand-mark size-${size}`} viewBox="0 0 24 24" aria-hidden>
      <path d={brand.path} fill="currentColor" />
    </svg>
  );
}
