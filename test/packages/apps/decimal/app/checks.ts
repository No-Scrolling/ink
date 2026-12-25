import Decimal from "decimal.js";

// 20 significant digits, the default precision.
export const checks = {
  arithmetic: () => [
    new Decimal("0.1").plus("0.2").toString(),
    new Decimal(2).pow(100).toFixed(),
    new Decimal(1).div(7).toSignificantDigits(20).toString(),
    new Decimal(2).sqrt().toString(),
    new Decimal("1e21").minus(1).toFixed(),
    new Decimal("-2.5").toDecimalPlaces(0, Decimal.ROUND_HALF_EVEN).toString(),
  ],
};
