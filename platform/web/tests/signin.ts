import { expect, type Page } from "@playwright/test";
import { TOTP } from "otpauth";

const account = "test-passkey";
const password = "Synthetic browser enrollment 74672 fixture";
const click = (page: Page, name: string) => page.getByRole("button", { name, exact: true }).click();

/** The virtual device lives only in an isolated Chromium test context. */
async function device(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  const { authenticatorId } = await cdp.send("WebAuthn.addVirtualAuthenticator", { options: {
    protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true,
    isUserVerified: true, automaticPresenceSimulation: true,
  } });
  return { cdp, authenticatorId };
}

async function backup(page: Page): Promise<string[]> {
  const list = page.getByRole("list", { name: "Account recovery codes" }).locator("code");
  await expect(list).toHaveCount(10);
  const codes = await list.allTextContents();
  expect(new Set(codes).size).toBe(10);
  await page.getByLabel("Last recovery code").fill(codes.at(-1) ?? "");
  await click(page, "Finish setup");
  return codes;
}

/** The server and browser test use different TOTP implementations. Never log the provisioning secret. */
async function pair(page: Page) {
  await click(page, "Set password and code");
  await page.getByLabel("New account password").fill(password);
  await page.getByLabel("Confirm password").fill(password);
  await click(page, "Pair authenticator");
  await expect(page.getByRole("img", { name: /QR code/ })).toBeVisible();
  await page.getByText("Enter a setup key manually").click();
  const secret = await page.getByLabel("Setup key").innerText();
  const factor = new TOTP({ secret, algorithm: "SHA256", digits: 6, period: 30 });
  const code = factor.generate();
  await page.getByLabel("Authenticator code").fill(code);
  await click(page, "Verify code");
  return { factor, code };
}

async function approval(page: Page) {
  const next = page.context().waitForEvent("page");
  await page.getByRole("link", { name: /Continue at/ }).click();
  const ceremony = await next;
  await expect(ceremony.getByRole("heading").first()).toBeVisible();
  expect(new URL(ceremony.url()).hash).toEqual("");
  return ceremony;
}

async function status(page: Page) {
  return page.evaluate(async () => (await fetch("/v2/devices", { headers: { "X-Sillok-Web": "2" } })).status);
}

/** Use the application ceremony and real PKCE exchange, including cookies and a persistent resident credential. */
export async function enroll(page: Page, token: string) {
  await page.getByLabel(/One-use enrollment code/).fill(token);
  await click(page, "Sign in to sync");
  const signup = await approval(page);
  await signup.setViewportSize({ width: 335, height: 740 });
  const { cdp, authenticatorId } = await device(signup);
  await signup.getByLabel("Account name").fill(account);
  await click(signup, "Continue");
  await click(signup, "Add passkey");
  await expect(signup.getByRole("heading", { name: "Save your recovery codes" })).toBeVisible();
  expect(await signup.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(335);
  const { credentials } = await cdp.send("WebAuthn.getCredentials", { authenticatorId });
  const [credential] = credentials;
  if (!credential?.isResidentCredential) throw new Error("Expected a resident credential");
  const codes = await backup(signup);
  await page.bringToFront();
  await expect(page.getByRole("button", { name: "Sign out", exact: true })).toBeVisible();
  const cookies = (await page.context().cookies()).filter(row => row.name.startsWith("__Host-sillok"));
  expect(cookies.length).toBe(2);
  expect(cookies.every(row => row.httpOnly && row.secure && row.sameSite === "Strict")).toBe(true);
  expect(await status(page)).toBe(200);
  return { credential, codes };
}

async function passwordLogin(page: Page, otp: string) {
  await click(page, "Use password and code");
  await page.getByLabel("Account name").fill(account);
  await page.getByLabel("Account password").fill(password);
  await page.getByLabel("Authenticator code").fill(otp);
  await click(page, "Sign in");
}

async function recover(page: Page, first: string, second: string) {
  await page.goto("/signin/");
  await click(page, "Recover account");
  await click(page, "Use two codes instead");
  await page.getByLabel("Account name").fill(account);
  await page.getByLabel("Recovery code", { exact: true }).fill(first);
  await page.getByLabel("Second recovery code").fill(second);
  await click(page, "Verify recovery");
}

export async function manage(page: Page, signup: Awaited<ReturnType<typeof enroll>>) {
  const settings = await page.context().newPage();
  await settings.goto("/signin/");
  const { cdp, authenticatorId } = await device(settings);
  await cdp.send("WebAuthn.addCredential", { authenticatorId, credential: signup.credential });
  await settings.getByLabel("Account name").fill(account);
  await click(settings, "Use a passkey");
  await expect(settings.getByRole("button", { name: "Remove" })).toBeDisabled();
  const { code, factor } = await pair(settings);
  await expect(settings.getByRole("heading", { name: "Security updated" })).toBeVisible();
  expect(await status(settings)).toBe(401);
  await settings.goto("/signin/");
  await passwordLogin(settings, code);
  await expect(settings.getByRole("alert")).toContainText("fresh code");
  await click(settings, "Start again");
  await passwordLogin(settings, factor.generate({ timestamp: Date.now() + 30_000 }));
  await expect(settings.getByRole("button", { name: "Remove" })).toBeEnabled();
  await expect(settings.getByRole("button", { name: "Disable" })).toBeEnabled();

  const [one, two] = signup.codes;
  if (!one || !two) throw new Error("Missing synthetic recovery codes");
  await recover(settings, one, two);
  await expect(settings.getByText("Set up a new sign-in")).toBeVisible();
  await pair(settings);
  await backup(settings);
  await expect(settings.getByRole("heading", { name: "Security updated" })).toBeVisible();
  await recover(settings, one, two);
  await expect(settings.getByRole("alert")).toContainText("fresh code");
  await settings.close();
}
