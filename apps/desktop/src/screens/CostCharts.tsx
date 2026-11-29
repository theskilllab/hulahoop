import { useState, type FocusEvent, type MouseEvent } from "react";

/** One line of a chart's value box: a colour key, what it is, and its value. */
export interface TipRow {
  color?: string;
  name: string;
  value: string;
}

interface Tip {
  left: number;
  top: number;
  title: string;
  rows: TipRow[];
}

type Point = MouseEvent<Element> | FocusEvent<Element>;

/**
 * The value box shared by the cost charts. A mark shows it on hover, on focus and
 * on click (for touch), and hides it when the pointer or focus leaves.
 */
export function useTip() {
  const [tip, setTip] = useState<Tip | null>(null);
  const show = (event: Point, title: string, rows: TipRow[]) => {
    const box = event.currentTarget.getBoundingClientRect();
    const left = Math.min(Math.max(box.left + box.width / 2, 130), window.innerWidth - 130);
    setTip({ left, top: box.top, title, rows });
  };
  const hide = () => setTip(null);
  const marks = (title: string, rows: TipRow[]) => ({
    onMouseEnter: (event: MouseEvent<Element>) => show(event, title, rows),
    onFocus: (event: FocusEvent<Element>) => show(event, title, rows),
    onClick: (event: MouseEvent<Element>) => show(event, title, rows),
    onMouseLeave: hide,
    onBlur: hide,
  });
  const box = tip ? (
    <div className="cost-tip" role="status" style={{ left: tip.left, top: tip.top }}>
      <strong>{tip.title}</strong>
      {tip.rows.map((row) => (
        <span key={row.name}>
          {row.color ? <i style={{ background: row.color }} /> : <i className="none" />}
          <span>{row.name}</span>
          <b>{row.value}</b>
        </span>
      ))}
    </div>
  ) : null;
  return { marks, box };
}

export interface Series {
  name: string;
  color: string;
  /** One value per day, in the order of `days`. */
  values: number[];
}

/** Daily columns stacked by series. Each column says its values on hover, focus or click. */
export function StackedBars({ days, series, format, label, total = "Total", marks }: {
  days: string[];
  series: Series[];
  format: (value: number) => string;
  label: string;
  total?: string;
  marks: ReturnType<typeof useTip>["marks"];
}) {
  const sums = days.map((_, day) => series.reduce((sum, entry) => sum + entry.values[day], 0));
  const max = Math.max(...sums, 0) || 1;
  return (
    <div className="cost-bars" role="group" aria-label={label}>
      {days.map((day, index) => {
        const rows: TipRow[] = series
          .filter((entry) => entry.values[index] > 0)
          .map((entry) => ({ color: entry.color, name: entry.name, value: format(entry.values[index]) }));
        if (rows.length !== 1) rows.push({ name: total, value: format(sums[index]) });
        return (
          <button
            type="button"
            className="cost-bar-col"
            key={day}
            aria-label={`${day}: ${rows.map((row) => `${row.name} ${row.value}`).join(", ")}`}
            {...marks(day, rows)}
          >
            <span className="cost-bar-track">
              {series.map((entry) => (
                <span key={entry.name} style={{ height: `${entry.values[index] / max * 100}%`, background: entry.color }} />
              ))}
            </span>
            <small>{day.slice(5)}</small>
          </button>
        );
      })}
    </div>
  );
}

export interface Dot {
  label: string;
  color: string;
  x: number;
  /** Success, 0 to 1. */
  y: number;
  rows: TipRow[];
}

/** A round number at or above `value`, so the last tick is one a person would write. */
export function niceMax(value: number): number {
  if (!(value > 0)) return 1;
  const power = 10 ** Math.floor(Math.log10(value));
  const lead = value / power;
  return (lead <= 1 ? 1 : lead <= 2 ? 2 : lead <= 5 ? 5 : 10) * power;
}

const W = 640, H = 300, LEFT = 48, RIGHT = 20, TOP = 14, BOTTOM = 46;

/** Success rate against a per-task amount, one dot per model, with both axes numbered. */
export function Scatter({ dots, xLabel, xFormat, target, marks }: {
  dots: Dot[];
  xLabel: string;
  xFormat: (value: number) => string;
  /** The success target, in percent, drawn as a line when set. */
  target: number | null;
  marks: ReturnType<typeof useTip>["marks"];
}) {
  if (!dots.length) return <p className="dim">No model has finished a merged task in this period.</p>;
  const width = W - LEFT - RIGHT, height = H - TOP - BOTTOM;
  const xMax = niceMax(Math.max(...dots.map((dot) => dot.x)) * 1.1);
  const lowest = Math.min(...dots.map((dot) => dot.y * 100), target ?? 100);
  const yMin = Math.max(0, Math.floor((lowest - 8) / 10) * 10);
  const yTop = yMin >= 100 ? 90 : yMin;
  const x = (value: number) => LEFT + value / xMax * width;
  const y = (value: number) => TOP + height - (value - yTop) / (100 - yTop) * height;
  const steps = [0, 1, 2, 3, 4];
  return (
    <div className="cost-scroll">
      <svg className="cost-scatter" viewBox={`0 0 ${W} ${H}`} role="group" aria-label={`Success rate against ${xLabel.toLowerCase()}, by model`}>
        {steps.map((step) => {
          const value = yTop + (100 - yTop) / 4 * step;
          return (
            <g key={`y${step}`}>
              <line x1={LEFT} x2={W - RIGHT} y1={y(value)} y2={y(value)} className="grid" />
              <text x={LEFT - 8} y={y(value) + 4} textAnchor="end" className="tick">{Math.round(value)}%</text>
            </g>
          );
        })}
        {steps.map((step) => (
          <text key={`x${step}`} x={x(xMax / 4 * step)} y={H - 26} textAnchor="middle" className="tick">{xFormat(xMax / 4 * step)}</text>
        ))}
        <text x={LEFT + width / 2} y={H - 6} textAnchor="middle" className="axis">{xLabel}</text>
        <text x={12} y={TOP + height / 2} textAnchor="middle" className="axis" transform={`rotate(-90 12 ${TOP + height / 2})`}>Run success</text>
        {target !== null && target >= yTop ? (
          <g>
            <line x1={LEFT} x2={W - RIGHT} y1={y(target)} y2={y(target)} className="target" />
            <text x={W - RIGHT - 4} y={y(target) - 5} textAnchor="end" className="tick">Target {target}%</text>
          </g>
        ) : null}
        {dots.map((dot) => {
          const cx = x(dot.x), cy = y(dot.y * 100), right = cx > LEFT + width * 0.72;
          return (
            <g key={dot.label}>
              <circle cx={cx} cy={cy} r={6} fill={dot.color} className="dot" />
              <text x={right ? cx - 11 : cx + 11} y={cy + 4} textAnchor={right ? "end" : "start"} className="name">{dot.label}</text>
              <circle
                cx={cx} cy={cy} r={14} className="hit" tabIndex={0} role="img"
                aria-label={`${dot.label}: ${dot.rows.map((row) => `${row.name} ${row.value}`).join(", ")}`}
                {...marks(dot.label, dot.rows)}
              />
            </g>
          );
        })}
      </svg>
    </div>
  );
}
