// One brand mark (monochrome, `currentColor`) or the neutral server glyph when no licensed mark exists.
import { brandFor } from "./brandMarks";
import { Glyph } from "./glyphs";

export function BrandMark({ name, size = 16 }: { name: string; size?: number }) {
  const brand = brandFor(name);
  if (!brand) return <Glyph kind="server" size={size} />;
  return (
    <svg className="brand-mark" width={size} height={size} viewBox="0 0 24 24" aria-hidden>
      <path d={brand.path} fill="currentColor" />
    </svg>
  );
}
