import dayjs from "dayjs";
import customParseFormat from "dayjs/plugin/customParseFormat";
import duration from "dayjs/plugin/duration";
import isoWeek from "dayjs/plugin/isoWeek";
import utc from "dayjs/plugin/utc";

for (const plugin of [customParseFormat, duration, isoWeek, utc]) dayjs.extend(plugin);

export const checks = {
  setters: () => {
    const date = dayjs.utc("2024-01-31T10:20:30.400Z");
    return [date.add(1, "month"), date.set("hour", 23), date.set("year", 2023).set("date", 5), date.startOf("quarter" as "year"), date.endOf("month"), date.startOf("week")].map(each => each.toISOString());
  },
  local: () => {
    const date = dayjs(new Date(2024, 1, 29, 8, 30)).set("minute", 5).set("month", 11).add(1, "day");
    return [date.year(), date.month(), date.date(), date.hour(), date.minute()];
  },
  format: () => dayjs.utc("2024-02-29T10:20:30Z").format("dddd D MMMM YYYY, HH:mm:ss.SSS Z"),
  parse: () => [dayjs.utc("29/02/2024 1:05 PM", "DD/MM/YYYY h:mm A").toISOString(), dayjs.utc("31/02/2024", "DD/MM/YYYY", true).isValid()],
  isoWeek: () => [dayjs.utc("2021-01-03").isoWeek(), dayjs.utc("2021-01-04").isoWeek()],
  duration: () => [dayjs.duration({ hours: 25, minutes: 3 }).toISOString(), dayjs.duration(3_725_000).format("HH:mm:ss")],
};
