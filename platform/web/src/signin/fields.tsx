import { Fingerprint } from "lucide";
import { Icon } from "../ui.tsx";

export function field(values: FormData, name: string): string {
  const value = values.get(name);
  return typeof value === "string" ? value : "";
}

export function Name() {
  return <label>Account name
    <input name="name" autocomplete="username" autocapitalize="none" spellcheck={false} required
      minlength={3} maxlength={48} pattern="[a-zA-Z0-9][a-zA-Z0-9._\-]{2,47}"
      title="Use 3 to 48 letters, digits, periods, underscores or hyphens, starting with a letter or digit."/>
  </label>;
}

export function Otp() {
  return <label>Authenticator code
    <input name="otp" autocomplete="one-time-code" inputmode="numeric" required
      pattern="[0-9]{6}" maxlength={6} title="Enter six digits." placeholder="000000"/>
  </label>;
}

export function Password() {
  return <label>Account password
    <input type="password" autocomplete="current-password" name="password" required maxlength={1024}/>
  </label>;
}

export function RecoveryCode(props: { text: string; name: string }) {
  return <label>{props.text}
    <input name={props.name} autocomplete="off" type="password" required minlength={26} maxlength={64}
      autocapitalize="characters" spellcheck={false}/>
  </label>;
}

export function Passkey(props: { add?: boolean; click?: () => void }) {
  return <button class="primary" type={props.click ? "button" : "submit"} onClick={() => props.click?.()}>
    <Icon name={Fingerprint} size={21}/>{props.add ? "Add passkey" : "Use a passkey"}
  </button>;
}
