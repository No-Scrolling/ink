import { bin, extent, group, ticks } from "d3-array";
import { scaleLinear, scaleTime } from "d3-scale";
import { arc, curveStep, line, pie } from "d3-shape";

export const checks = {
  arrays: () => [ticks(0, 1, 5), extent([3, 1, 2]), [...group([1, 2, 3], each => each % 2)], bin().domain([0, 4]).thresholds([1, 2, 3])([0, 1, 1, 3]).map(each => each.length)],
  linear: () => {
    const scale = scaleLinear().domain([0, 10]).range([0, 200]);
    const nice = scaleLinear().domain([0.21, 9.6]).nice();
    return [scale(2.5), scale.invert(50), nice.domain(), scaleLinear<string>().domain([0, 1]).range(["#000", "#fff"])(0.5), scale.tickFormat(5, ".1f")(2), scaleLinear().domain([0, 4e6]).tickFormat(4, "s")(3e6)];
  },
  time: () => {
    const scale = scaleTime().domain([new Date(2024, 0, 1), new Date(2024, 0, 3)]).range([0, 100]);
    return [scale(new Date(2024, 0, 2)), scale.tickFormat()(new Date(2024, 1, 1)), scale.ticks(2).length];
  },
  shapes: () => [
    line()([[0, 0], [10, 5], [20, 0]]),
    line().curve(curveStep)([[0, 0], [10, 5]]),
    arc()({ innerRadius: 0, outerRadius: 10, startAngle: 0, endAngle: Math.PI }),
    pie()([1, 3]).map(each => [each.index, Math.round(each.startAngle * 180 / Math.PI), Math.round(each.endAngle * 180 / Math.PI)]),
  ],
};
