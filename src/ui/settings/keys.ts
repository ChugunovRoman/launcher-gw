// Human-readable names of engine key ids (display only; the file format is untouched).
const NAMES: Record<string, string> = {
  mouse1: "Mouse 1",
  mouse2: "Mouse 2",
  mouse3: "Mouse 3",
  mouse4: "Mouse 4",
  mouse5: "Mouse 5",
  kLCONTROL: "L Ctrl",
  kRCONTROL: "R Ctrl",
  kLSHIFT: "L Shift",
  kRSHIFT: "R Shift",
  kLMENU: "L Alt",
  kRMENU: "R Alt",
  kLWIN: "L Win",
  kRWIN: "R Win",
  kRETURN: "Enter",
  kESCAPE: "Esc",
  kBACK: "Backspace",
  kTAB: "Tab",
  kSPACE: "Space",
  kCAPITAL: "Caps Lock",
  kINSERT: "Insert",
  kDELETE: "Delete",
  kHOME: "Home",
  kEND: "End",
  kPGUP: "Page Up",
  kPGDN: "Page Down",
  kUP: "↑",
  kDOWN: "↓",
  kLEFT: "←",
  kRIGHT: "→",
  kMINUS: "-",
  kEQUALS: "=",
  kLBRACKET: "[",
  kRBRACKET: "]",
  kBACKSLASH: "\\",
  kSEMICOLON: ";",
  kAPOSTROPHE: "'",
  kGRAVE: "`",
  kCOMMA: ",",
  kPERIOD: ".",
  kSLASH: "/",
  kNUMLOCK: "Num Lock",
  kDIVIDE: "Num /",
  kMULTIPLY: "Num *",
  kSUBTRACT: "Num -",
  kADD: "Num +",
  kNUMPADENTER: "Num Enter",
  kNUMPAD_DECIMAL: "Num .",
  kPRINTSCREEN: "Print Screen",
  kSCROLL: "Scroll Lock",
  kPAUSE: "Pause",
};

export const NO_KEY_LABEL = "—";

export function keyLabel(key: string | undefined | null): string {
  if (!key || key === "---") return NO_KEY_LABEL;
  if (NAMES[key]) return NAMES[key];
  const num = /^kNUMPAD(\d)$/.exec(key);
  if (num) return `Num ${num[1]}`;
  // kA -> A, kF5 -> F5, k1 -> 1
  if (/^k[A-Z0-9]+$/.test(key)) return key.slice(1);
  return key;
}
