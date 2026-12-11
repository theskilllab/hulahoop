import { useState } from "react";
import { playSound, setSoundsOn, soundsOn } from "../sounds";

/** "Play sounds" in Personal settings, kept on this device. Ticking it plays the Inbox sound, so the person hears what they switched on. */
export default function SoundSetting() {
  const [on, setOn] = useState(soundsOn);

  const toggle = (next: boolean) => {
    setOn(next);
    setSoundsOn(next);
    if (next) playSound("inbox");
  };

  return (
    <div className="settings-block">
      <span className="field-label">Sounds</span>
      <label className="check">
        <input type="checkbox" checked={on} onChange={(event) => toggle(event.target.checked)} />
        Play sounds
      </label>
      <span className="dim small">We notify you when tasks reach your Inbox or when they are done.</span>
    </div>
  );
}
