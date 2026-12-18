export type CapacityScale = "tokens" | "bytes";

const BASE: Record<CapacityScale, number> = {
  tokens: 1_000,
  bytes: 1024,
};

export const CONTEXT_WINDOW_PRESETS = [
  8_000,
  16_000,
  32_000,
  64_000,
  128_000,
  200_000,
  256_000,
  400_000,
  512_000,
  1_000_000,
] as const;

export const CONTEXT_BUDGET_PRESETS = [
  16_000,
  24_000,
  32_000,
  64_000,
  128_000,
  256_000,
  512_000,
  1_000_000,
] as const;

export function parseCapacity(raw: string, scale: CapacityScale): number | null {
  const match = /^(\d+)(?:\.(\d+))?\s*([km])?$/i.exec(raw.trim());
  if (match === null) {
    return null;
  }
  const base = BASE[scale];
  const suffix = match[3]?.toUpperCase();
  const factor = suffix === "K" ? base : suffix === "M" ? base * base : 1;
  const whole = Number(match[1]) * factor;
  const fraction = (match[2] ?? "").replace(/0+$/, "");
  if (!Number.isSafeInteger(whole) || fraction.length > 20) {
    return null;
  }
  if (!fraction) {
    return whole;
  }
  const numerator = BigInt(fraction) * BigInt(factor);
  const denominator = 10n ** BigInt(fraction.length);
  const result = whole + Number(numerator / denominator);
  return numerator % denominator === 0n && Number.isSafeInteger(result) ? result : null;
}

function trimmedDecimal(value: number, digits = 2): string {
  return value.toFixed(digits).replace(/\.?0+$/, "");
}

export function formatCompactNumber(value: number): string {
  if (!Number.isFinite(value)) {
    return "0";
  }
  const sign = value < 0 ? "-" : "";
  const absolute = Math.abs(value);
  if (absolute >= 999_995) {
    return `${sign}${trimmedDecimal(absolute / 1_000_000)}M`;
  }
  if (absolute >= 1_000) {
    return `${sign}${trimmedDecimal(absolute / 1_000)}K`;
  }
  return `${sign}${Math.round(absolute)}`;
}

export function formatExactCapacity(
  value: number,
  scale: CapacityScale,
): string {
  if (!Number.isFinite(value) || value < 0) {
    return "";
  }
  if (value > Number.MAX_SAFE_INTEGER / 100) {
    return String(value);
  }
  const base = BASE[scale];
  const units: ReadonlyArray<[string, number]> = [
    ["M", base * base],
    ["K", base],
  ];
  for (const [suffix, factor] of units) {
    if (value < factor) {
      continue;
    }
    const hundredths = value * 100;
    if (hundredths % factor === 0) {
      const quotient = hundredths / factor / 100;
      return `${trimmedDecimal(quotient)}${suffix}`;
    }
  }
  return String(value);
}

export function matchingPreset(
  raw: string,
  presets: readonly number[],
  scale: CapacityScale,
): number | null {
  const parsed = parseCapacity(raw, scale);
  return parsed !== null && presets.includes(parsed) ? parsed : null;
}
