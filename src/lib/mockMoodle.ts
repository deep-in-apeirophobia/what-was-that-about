// The Moodle connector in the browser mock (see mock.ts). Two kinds of site: a Persian MBA
// portal like the one the connector was built for (old BigBlueButton plugin, Adobe Connect,
// Aparat links) and an English university on a current Moodle. Addresses pick the case:
// "sso" → single sign-on, "nomobile" → app service off, "notmoodle" → not a Moodle site,
// ".ir" or "postmba" → the Persian site. The password "wrong" fails.

import type {
  MoodleCourse,
  MoodleCourseRecordings,
  MoodleImportResult,
  MoodleItem,
  MoodleItemKind,
  MoodleSection,
  MoodleSite,
  MoodleSiteCheck,
  Recording,
} from "./types";

export interface MoodleMockDeps {
  /** Make a library recording with this title, as an import would. */
  importAs: (title: string, ext: string) => Promise<Recording>;
  /** Whether a recording is still in the library. */
  exists: (id: string) => boolean;
  /** A seeded recording to show as "already imported". */
  seededId: string;
}

type Args = Record<string, unknown>;

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const DAY = 86_400;
const now = () => Math.floor(Date.now() / 1000);

const sites: (MoodleSite & { persian: boolean })[] = [];
const imported = new Map<string, string>(); // `${siteUrl} ${itemId}` → recording id
const listings = new Map<string, MoodleCourseRecordings>();

function rootOf(address: string): { url: string; host: string; courseId: number | null; https: boolean } {
  const a = address.trim();
  if (!a) throw new Error("Type your Moodle site's address.");
  const withScheme = /^[a-z]+:\/\//i.test(a) ? a : `https://${a}`;
  let u: URL;
  try {
    u = new URL(withScheme);
  } catch {
    throw new Error("That isn't a web address.");
  }
  if (!/^https?:$/.test(u.protocol) || !u.hostname.includes(".")) throw new Error("That isn't a web address.");
  const m = /\/course\/view\.php$/.exec(u.pathname);
  const courseId = m ? Number(u.searchParams.get("id")) || null : null;
  const cut = u.pathname.split("/").filter(Boolean);
  const stop = cut.findIndex((p) => /^(course|mod|login|my|user|admin|index\.php|webservice|pluginfile\.php)$/.test(p) || p.endsWith(".php"));
  const path = (stop < 0 ? cut : cut.slice(0, stop)).join("/");
  return { url: `${u.protocol}//${u.host}${path ? `/${path}` : ""}`, host: u.hostname, courseId, https: u.protocol === "https:" };
}

const isPersian = (host: string) => host.endsWith(".ir") || host.includes("postmba");

function check(address: string): MoodleSiteCheck {
  const { url, host, courseId, https } = rootOf(address);
  if (host.includes("notmoodle")) throw new Error(`${host} doesn't look like a Moodle site, or it is older than Moodle 3.2 (the server answered 404 Not Found).`);
  const sso = host.includes("sso");
  const off = host.includes("nomobile");
  return {
    url,
    siteName: isPersian(host) ? "پورتال آموزش های کاربردی" : sso ? "Northfield College" : "Riverside University",
    mobileService: !off,
    login: sso ? "browser" : "app",
    maintenance: false,
    https,
    courseId,
    loginViaEmail: true,
    identityProviders: sso ? ["Microsoft"] : [],
    problem: off
      ? "This site has the Moodle app's service turned off, so other apps can't sign in to it. Ask the site's administrators to turn on web services for mobile devices."
      : sso
        ? "This site signs you in on a web page (single sign-on) rather than with a username and password typed into the app. What Was That About can't sign in to such sites yet; download the recordings from the website and drop them onto the app instead."
        : null,
    warning: https
      ? null
      : "This site doesn't use https: your password travels unencrypted, and BigBlueButton and Adobe Connect recordings can't be reached (Moodle opens web sessions for apps only over https).",
  };
}

const FA_COURSES: [number, string, string][] = [
  [263, "مدیریت بازاریابی", "MBA-MKT-1403"],
  [251, "اقتصاد مدیریتی", "MBA-ECO-1403"],
  [240, "رفتار سازمانی", "MBA-OB-1402"],
  [212, "حسابداری مدیریت", "MBA-ACC-1402"],
];
const EN_COURSES: [number, string, string][] = [
  [41, "Introduction to Microeconomics", "ECON101"],
  [57, "Research Methods in Psychology", "PSY210"],
  [3, "Statistics for the Social Sciences", "STAT150"],
];

function courses(persian: boolean): MoodleCourse[] {
  const t = now();
  return (persian ? FA_COURSES : EN_COURSES).map(([id, name, shortName], i) => ({
    id,
    name,
    shortName,
    startDate: t - (40 + i * 120) * DAY,
    endDate: i === 0 ? t + 60 * DAY : t - i * 30 * DAY,
    lastAccess: t - (i * 9 + 1) * 3600 * (i + 1),
    hidden: i === 3,
  }));
}

let itemSeq = 0;
function item(
  cmid: number,
  activity: string,
  title: string,
  kind: MoodleItemKind,
  extra: Partial<MoodleItem> & { idPart?: string } = {},
): MoodleItem {
  const { idPart, ...rest } = extra;
  const prefix = kind === "bigBlueButton" ? "bbb" : kind === "adobeConnect" ? "connect" : kind === "file" ? "file" : "link";
  return {
    id: `${prefix}:${cmid}:${idPart ?? ++itemSeq}`,
    cmid,
    activity,
    title,
    kind,
    webUrl: null,
    mimeType: null,
    size: null,
    date: null,
    durationSec: null,
    importable: kind !== "youTube" && kind !== "aparat",
    note: kind === "youTube" ? "YouTube videos can't be imported yet." : kind === "aparat" ? "Aparat videos can't be imported yet." : null,
    recordingId: null,
    ...rest,
  };
}

const FA_DIGITS = "۰۱۲۳۴۵۶۷۸۹";
const fa = (n: number) => String(n).replace(/\d/g, (d) => FA_DIGITS[Number(d)]);

function persianCourse(courseId: number): MoodleCourseRecordings {
  const t = now();
  const week = (n: number) => t - (8 - n) * 7 * DAY;
  const topics = ["مقدمه و مفاهیم پایه", "تحلیل بازار و رقبا", "بخش‌بندی و هدف‌گیری", "آمیخته بازاریابی", "قیمت‌گذاری", "برند و جایگاه‌یابی", "بازاریابی دیجیتال"];
  const sections: MoodleSection[] = [
    {
      id: 1,
      number: 0,
      name: "General",
      items: [item(900, "معرفی درس", "معرفی درس", "file", { idPart: "/moarefi.mp4", mimeType: "video/mp4", size: 86_400_000, date: week(0) })],
    },
  ];
  topics.forEach((topic, i) => {
    const n = i + 1;
    const items: MoodleItem[] = [
      item(1000 + n, "کلاس آنلاین", `جلسه ${fa(n)} – ${topic}`, "bigBlueButton", {
        idPart: `f00d${n}-17${n}0000000000`,
        date: week(n) + 17 * 3600,
        durationSec: (88 + ((n * 7) % 15)) * 60,
        note: "presentation playback",
      }),
    ];
    if (n <= 3) {
      items.push(
        item(1100 + n, `فایل صوتی جلسه ${fa(n)}`, `فایل صوتی جلسه ${fa(n)}`, "file", {
          idPart: `/session${n}.m4a`,
          mimeType: "audio/mp4",
          size: 61_000_000 + n * 3_100_000,
          date: week(n) + DAY,
        }),
      );
    }
    if (n === 2) items.push(item(1201, "ویدیو تکمیلی در آپارات", "ویدیو تکمیلی در آپارات", "aparat", { date: week(n) }));
    if (n === 4) {
      items.push(
        item(1301, "کلاس ادوبی کانکت (ترم قبل)", "جلسه جبرانی – آمیخته بازاریابی", "adobeConnect", { idPart: "98765" }),
        item(1302, "Philip Kotler on Marketing", "Philip Kotler on Marketing", "youTube", { date: week(n) }),
      );
    }
    sections.push({ id: 10 + n, number: n, name: `جلسه ${fa(n)}: ${topic}`, items });
  });
  return { courseId, sections, notices: [] };
}

function englishCourse(courseId: number): MoodleCourseRecordings {
  const t = now();
  const week = (n: number) => t - (6 - n) * 7 * DAY;
  const sections: MoodleSection[] = [];
  for (let n = 1; n <= 5; n++) {
    const items: MoodleItem[] = [
      item(2000 + n, `Lecture ${n}`, `Lecture ${n}`, "file", {
        idPart: `/lecture-${n}.mp4`,
        mimeType: "video/mp4",
        size: 320_000_000 + n * 41_000_000,
        date: week(n),
      }),
    ];
    if (n % 2 === 1) {
      items.push(
        item(2100, "Live seminar room", `Seminar ${n} – questions and answers`, "bigBlueButton", {
          idPart: String(300 + n),
          date: week(n) + 2 * DAY,
          durationSec: (45 + n * 3) * 60,
          note: "video playback",
        }),
      );
    }
    if (n === 2) items.push(item(2201, "Interview with the author (audio)", "Interview with the author (audio)", "mediaLink", { date: week(n) }));
    if (n === 3) items.push(item(2202, "Guest talk on YouTube", "Guest talk on YouTube", "youTube", { date: week(n) }));
    sections.push({ id: 100 + n, number: n, name: `Week ${n}`, items });
  }
  const notices: string[] = [];
  if (courseId === 3) {
    notices.push(
      "BigBlueButton and Adobe Connect recordings couldn't be listed: Moodle lets apps open a web session only once every 6 minutes, and one was opened recently (perhaps by the Moodle app). Try again in a few minutes.",
    );
    sections[0].items.push(
      item(2300, "Lab sessions (old room)", "Lab sessions (old room)", "bigBlueButton", {
        idPart: "-",
        importable: false,
        note: "Its recordings couldn't be listed (see above).",
      }),
    );
  }
  return { courseId, sections, notices };
}

function site(id: string) {
  const s = sites.find((x) => x.id === id);
  if (!s) throw new Error("That Moodle site isn't connected any more.");
  return s;
}

const extOf = (it: MoodleItem) =>
  it.mimeType === "audio/mp4" ? "m4a" : it.kind === "mediaLink" ? "mp3" : it.mimeType?.startsWith("audio/") ? "mp3" : "mp4";

export function moodleHandlers(deps: MoodleMockDeps): Record<string, (args: Args) => unknown> {
  const listing = (siteId: string, courseId: number) => {
    const s = site(siteId);
    const key = `${siteId} ${courseId}`;
    let l = listings.get(key);
    if (!l) {
      l = s.persian ? persianCourse(courseId) : englishCourse(courseId);
      // one lecture of the first course was imported in an earlier session
      if (s.persian && courseId === FA_COURSES[0][0]) imported.set(`${s.url} ${l.sections[1].items[0].id}`, deps.seededId);
      listings.set(key, l);
    }
    for (const it of l.sections.flatMap((x) => x.items)) {
      const rid = imported.get(`${s.url} ${it.id}`) ?? null;
      it.recordingId = rid && deps.exists(rid) ? rid : null;
    }
    return structuredClone(l);
  };

  return {
    moodle_check_site: async (args) => {
      await sleep(600);
      return check(String(args.address ?? ""));
    },
    moodle_add_site: async (args) => {
      await sleep(900);
      const c = check(String(args.address ?? ""));
      if (c.problem) throw new Error(c.problem);
      const username = String(args.username ?? "").trim();
      if (!username || String(args.password ?? "") === "wrong") throw new Error("The username or password is wrong.");
      const host = new URL(c.url).hostname;
      const persian = isPersian(host);
      const existing = sites.find((s) => s.url === c.url && s.username.toLowerCase() === username.toLowerCase());
      const s = {
        id: existing?.id ?? `site-${Date.now().toString(36)}`,
        url: c.url,
        siteName: c.siteName,
        username,
        fullName: persian ? "سارا احمدی" : "Sam Taylor",
        release: persian ? "3.8.2 (Build: 20200309)" : "4.4.3 (Build: 20240916)",
        addedAt: existing?.addedAt ?? new Date().toISOString(),
        needsSignIn: false,
        webSessions: c.https,
        persian,
      };
      if (existing) Object.assign(existing, s);
      else sites.push(s);
      const { persian: _p, ...pub } = s;
      return pub;
    },
    moodle_list_sites: () => sites.map(({ persian: _p, ...pub }) => pub),
    moodle_remove_site: (args) => {
      const i = sites.findIndex((s) => s.id === args.siteId);
      if (i >= 0) sites.splice(i, 1);
    },
    moodle_list_courses: async (args) => {
      await sleep(500);
      return courses(site(String(args.siteId)).persian);
    },
    moodle_list_recordings: async (args) => {
      await sleep(900);
      return listing(String(args.siteId), Number(args.courseId));
    },
    moodle_import: async (args) => {
      await sleep(400);
      const s = site(String(args.siteId));
      const l = listing(String(args.siteId), Number(args.courseId));
      const all = new Map(l.sections.flatMap((x) => x.items).map((it) => [it.id, it]));
      const out: MoodleImportResult[] = [];
      for (const id of (args.itemIds as string[]) ?? []) {
        const it = all.get(id);
        if (!it) {
          out.push({ itemId: id, recording: null, error: "This item isn't in the course any more. Reload the course." });
        } else if (!it.importable) {
          out.push({ itemId: id, recording: null, error: it.note ?? "This item can't be imported." });
        } else if (it.kind === "adobeConnect") {
          out.push({
            itemId: id,
            recording: null,
            error: "The app couldn't open the site's web pages, where this recording is listed: Moodle lets apps open a web session only once every 6 minutes, and one was opened recently (perhaps by the Moodle app). Try again in a few minutes.",
          });
        } else {
          const rec = await deps.importAs(it.title, extOf(it));
          imported.set(`${s.url} ${it.id}`, rec.id);
          out.push({ itemId: id, recording: rec, error: null });
        }
      }
      return out;
    },
  };
}
