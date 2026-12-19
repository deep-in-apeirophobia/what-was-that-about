// The Moodle flow against the browser mock (lib/mockMoodle.ts), as `pnpm dev` runs it.
import { afterEach, describe, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MoodleDialog } from "./MoodleDialog";
import { useMoodle } from "../store/moodle";
import { useLibrary } from "../store/library";
import { api } from "../lib/api";

afterEach(async () => {
  cleanup();
  for (const s of await api.moodleListSites()) await api.moodleRemoveSite(s.id);
  useMoodle.setState({ open: false, sites: [], step: { name: "sites" } });
});

const slow = { timeout: 4000 };

async function signIn(address: string, password = "secret") {
  render(<MoodleDialog />);
  await act(() => useMoodle.getState().openDialog());
  fireEvent.change(screen.getByPlaceholderText("moodle.example.edu"), { target: { value: address } });
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await screen.findByLabelText(/Username/, undefined, slow);
  fireEvent.change(screen.getByLabelText(/Username/), { target: { value: "student" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: password } });
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
}

describe("MoodleDialog", () => {
  it("connects a site from a course address and imports the new lectures", async () => {
    await signIn("portal.postmba.org/course/view.php?id=263");
    // the pasted course opens directly
    const first = await screen.findByText("جلسه ۱ – مقدمه و مفاهیم پایه", undefined, slow);
    expect(await screen.findByText("مدیریت بازاریابی", undefined, slow)).toBeTruthy();

    // the first lecture was imported before: marked, not selectable
    const row = first.closest("label")!;
    expect(within(row).getByText("In library")).toBeTruthy();
    expect((within(row).getByRole("checkbox") as HTMLInputElement).disabled).toBe(true);
    // Aparat and YouTube are listed but can't be imported
    const aparat = screen.getByText("ویدیو تکمیلی در آپارات").closest("label")!;
    expect((within(aparat).getByRole("checkbox") as HTMLInputElement).disabled).toBe(true);
    expect(within(aparat).getByText("Aparat videos can't be imported yet.")).toBeTruthy();

    const all = screen.getByLabelText(/Select all new/);
    fireEvent.click(all);
    const importButton = screen.getByRole("button", { name: /^Import \d+$/ });
    const n = Number(importButton.textContent!.replace(/\D/g, ""));
    expect(n).toBeGreaterThan(5);
    const before = useLibrary.getState().recordings.length;
    fireEvent.click(importButton);

    // the mock's Adobe Connect recording fails; it stays selected with its reason
    expect(await screen.findByText(/couldn't open the site's web pages/, undefined, slow)).toBeTruthy();
    expect(useLibrary.getState().recordings.length).toBe(before + n - 1);
    expect(screen.getAllByText("In library").length).toBe(n);
    expect(screen.getByRole("button", { name: "Import 1" })).toBeTruthy();
  }, 15000);

  it("keeps address and sign-in fields left to right, and explains SSO sites", async () => {
    render(<MoodleDialog />);
    await act(() => useMoodle.getState().openDialog());
    const address = screen.getByPlaceholderText("moodle.example.edu");
    expect(address.getAttribute("dir")).toBe("ltr");
    fireEvent.change(address, { target: { value: "lms.sso.example.edu" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText(/single sign-on/, undefined, slow)).toBeTruthy();
    expect(screen.queryByLabelText(/Username/)).toBeNull();

    fireEvent.change(address, { target: { value: "portal.postmba.org" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    const user = await screen.findByLabelText(/Username/, undefined, slow);
    expect(user.getAttribute("dir")).toBe("ltr");
    expect(screen.getByLabelText("Password").getAttribute("dir")).toBe("ltr");
  }, 10000);

  it("shows a wrong password and lets the user try again", async () => {
    await signIn("moodle.riverside.edu", "wrong");
    expect(await screen.findByText("The username or password is wrong.", undefined, slow)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "right" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    // no course in the address: the course list
    expect(await screen.findByText("Introduction to Microeconomics", undefined, slow)).toBeTruthy();
    fireEvent.click(screen.getByText("Statistics for the Social Sciences"));
    expect(await screen.findByText(/only once every 6 minutes/, undefined, slow)).toBeTruthy();
  }, 15000);
});
