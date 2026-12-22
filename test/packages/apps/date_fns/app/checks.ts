import { addBusinessDays, addMonths, differenceInCalendarDays, eachDayOfInterval, format, formatDistance, formatDistanceStrict, getISOWeek, isValid, parse, parseISO } from "date-fns";
import { de } from "date-fns/locale";

// Built from local components, so the results do not depend on the time zone.
const date = new Date(2024, 2, 5, 14, 7, 9);

export const checks = {
  format: () => [
    format(date, "EEEE d MMMM yyyy, HH:mm:ss"),
    format(date, "PPpp"),
    format(date, "do MMM yy 'at' h a"),
    format(date, "d. MMMM yyyy", { locale: de }),
  ],
  arithmetic: () => [
    format(addBusinessDays(new Date(2024, 2, 1), 3), "yyyy-MM-dd"),
    format(addMonths(new Date(2024, 0, 31), 1), "yyyy-MM-dd"),
    differenceInCalendarDays(new Date(2024, 11, 25), new Date(2024, 0, 1)),
    eachDayOfInterval({ start: new Date(2024, 1, 1), end: new Date(2024, 1, 29) }).length,
    getISOWeek(new Date(2024, 11, 30)),
  ],
  distance: () => [
    formatDistanceStrict(new Date(2024, 0, 1), new Date(2024, 0, 3)),
    formatDistance(new Date(2024, 0, 1, 0, 0), new Date(2024, 0, 1, 0, 44)),
    formatDistance(new Date(2024, 0, 1, 1, 30), new Date(2024, 0, 1), { addSuffix: true }),
  ],
  parsing: () => [
    format(parse("31/12/2024", "dd/MM/yyyy", new Date(2000, 0, 1)), "yyyy-MM-dd"),
    isValid(parse("31/02/2024", "dd/MM/yyyy", new Date(2000, 0, 1))),
    parseISO("2024-03-05T12:00:00+01:00").toISOString(),
  ],
};
