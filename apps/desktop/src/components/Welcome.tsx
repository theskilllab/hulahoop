import type { InputHTMLAttributes, ReactNode } from "react";

import Icon from "../Icon";
import Logo from "./Logo";
import "./Welcome.css";

/** Where the app's work runs: on this machine, or on a server the team runs. */
export type Where = "local" | "server";

/** The first screen's frame: a centred column with the logo, a title and a subtitle above its content. */
export default function Welcome({
  title,
  subtitle,
  children,
}: {
  title: string;
  subtitle: string;
  children: ReactNode;
}) {
  return (
    <main className="welcome">
      <div className="wl-card">
        <div className="wl-head">
          <Logo size={40} />
          <div>
            <h1>{title}</h1>
            <p className="muted">{subtitle}</p>
          </div>
        </div>
        {children}
      </div>
    </main>
  );
}

const CHOICES: { value: Where; icon: string; title: string; detail: string }[] = [
  { value: "local", icon: "laptop", title: "This Mac", detail: "Everything stays on this computer." },
  { value: "server", icon: "server", title: "A server", detail: "Sign in to one your team runs." },
];

/** The two tiles that choose where the workspace lives, as one radio group. */
export function WelcomeChoices({ value, onChange }: { value: Where; onChange: (where: Where) => void }) {
  return (
    <div className="wl-choices" role="radiogroup" aria-label="Where should Hulahoop connect?">
      {CHOICES.map((choice) => (
        <label key={choice.value} className={value === choice.value ? "wl-choice on" : "wl-choice"}>
          <input
            type="radio"
            name="wl-mode"
            value={choice.value}
            checked={value === choice.value}
            onChange={() => onChange(choice.value)}
          />
          <span className="wl-ci">
            <Icon name={choice.icon} size={18} />
          </span>
          <strong>{choice.title}</strong>
          <span className="muted">{choice.detail}</span>
        </label>
      ))}
    </div>
  );
}

/**
 * One labelled field of the welcome forms. `type` is required: the shared form
 * rule themes inputs by their type, so an untyped input would keep the browser's look.
 */
export function WelcomeField({
  label,
  hint,
  type,
  ...input
}: { label: string; hint?: ReactNode; type: "text" | "email" | "password" } & Omit<
  InputHTMLAttributes<HTMLInputElement>,
  "type"
>) {
  return (
    <label className="field">
      <span className="field-label">{label}</span>
      <input className="wl-in" type={type} {...input} />
      {hint && <span className="hint">{hint}</span>}
    </label>
  );
}
