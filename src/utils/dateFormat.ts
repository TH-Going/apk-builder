const MONTH_MAP: Record<string, string> = {
  jan: "01",
  feb: "02",
  mar: "03",
  apr: "04",
  may: "05",
  jun: "06",
  jul: "07",
  aug: "08",
  sep: "09",
  oct: "10",
  nov: "11",
  dec: "12",
};

const KEYTOOL_DATE_RE =
  /^[A-Za-z]{3}\s+([A-Za-z]{3})\s+(\d{1,2})\s+\d{2}:\d{2}:\d{2}\s+.+?\s+(\d{4})$/;
const YMD_PREFIX_RE = /^(\d{4}-\d{2}-\d{2})\b/;

/** 将历史英文日期（如 "Sat Apr 28 16:24:13 GMT+08:00 2125"）或带时分秒日期统一展示为 YYYY-MM-DD */
export function formatDisplayDateTime(raw?: string | null): string {
  const text = raw?.trim() ?? "";
  if (!text) return "";
  const ymdMatch = YMD_PREFIX_RE.exec(text);
  if (ymdMatch) {
    return ymdMatch[1];
  }
  const match = KEYTOOL_DATE_RE.exec(text);
  if (match) {
    const month = MONTH_MAP[match[1].toLowerCase()];
    if (month) {
      const day = match[2].padStart(2, "0");
      return `${match[3]}-${month}-${day}`;
    }
  }
  return text;
}
