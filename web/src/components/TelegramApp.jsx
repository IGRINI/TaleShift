import { useEffect, useLayoutEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { openTelegramSession, prepareTelegram } from "../telegram.js";
import Icon from "./Icon.jsx";

function Horizon() {
  return (
    <svg className="telegram-horizon" viewBox="0 0 320 258" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id="twilight" x2="0" y2="1">
          <stop stopColor="#182338" /><stop offset=".45" stopColor="#475a76" />
          <stop offset=".72" stopColor="#f9a27e" /><stop offset="1" stopColor="#ffc796" />
        </linearGradient>
        <linearGradient id="river" x2="0" y2="1">
          <stop stopColor="#f6b08a" /><stop offset="1" stopColor="#3b6373" />
        </linearGradient>
        <clipPath id="gate"><path d="M56 228V123a104 104 0 0 1 208 0v105Z" /></clipPath>
        <path id="pine" d="M0 0 -5 14 -2 13 -9 24 -5 23 -12 35 -1 33 -1 40H1V33L12 35 5 23 9 24 2 13 5 14Z" />
        <path id="spark" d="M0 -7 1.4 -1.6 6 0 1.4 1.6 0 7 -1.4 1.6 -6 0 -1.4 -1.6Z" />
      </defs>
      <path d="M48 193V123a112 112 0 0 1 224 0v70" stroke="#ffbf90" opacity=".36" />
      <g clipPath="url(#gate)">
        <path d="M56 18H264V233H56Z" fill="url(#twilight)" />
        <circle cx="181" cy="139" r="44" fill="#ffb38d" opacity=".2" />
        <circle cx="181" cy="139" r="36" fill="#ffdcaa" />
        <path d="M48 93 98 131 111 122 163 174 222 133 243 145 267 119V234H48Z" fill="#826d7c" />
        <path d="M49 103 83 126 116 156 138 152 165 175 185 160 222 154 265 117V228H49Z" fill="#485774" />
        <path d="M49 147 103 166 122 164 160 183 204 171 237 145 268 139V228H49Z" fill="#284459" />
        <path d="M86 147V119H94V107H90L99 80 107 107H104V123H110V114H108L115 99 122 114H120V151L135 157 158 178 80 169Z" fill="#20354b" />
        <path d="M99 84V70L114 73 99 77" stroke="#1b2f48" fill="#ffac85" />
        <path d="M98 111V116M98 122V127M114 121V125" stroke="#ffce91" strokeWidth="2" />
        <path d="M47 132 85 143 114 147 148 169 169 183H45Z" fill="#20354b" />
        <path d="M119 181H220L229 235H94Z" fill="url(#river)" />
        <path d="M164 184H191M171 187H202M144 192H179M172 196H190M144 204H166" stroke="#ffdda6" strokeLinecap="round" opacity=".65" />
        <g fill="#15283a">
          <path d="M43 149 108 171 131 183 166 189 105 196 155 204 181 234H37ZM278 149 213 177 194 182 225 190 169 202 203 216 160 234H274Z" />
          {[68, 80, 95, 106, 226, 238, 251].map((x, i) =>
            <use key={x} href="#pine" transform={`translate(${x} ${[119,137,148,156,147,127,108][i]}) scale(${[1.4,1,.75,.66,.82,1.3,1.65][i]})`} />)}
        </g>
      </g>
      <g fill="#101e2d">
        <path d="M12 224Q91 191 152 229L144 237H37ZM181 237Q238 195 307 224L280 237Z" />
        <use href="#pine" transform="translate(55 129) scale(2.6)" />
        <use href="#pine" transform="translate(81 160) scale(1.7)" />
        <use href="#pine" transform="translate(249 162) scale(1.6)" />
        <use href="#pine" transform="translate(274 146) scale(2.2)" />
      </g>
      <g fill="#ffdaac">
        <use href="#spark" x="48" y="106" /><use href="#spark" x="272" y="106" />
        <use href="#spark" x="160" y="12" /><use href="#spark" x="135" y="69" />
        <use href="#spark" x="219" y="91" />
        <path d="M38 237H139M181 237H282M151 237H169" stroke="currentColor" opacity=".5" />
        <use href="#spark" x="160" y="237" />
        {[[91,78],[112,61],[149,49],[174,75],[191,45],[214,69],[157,102],[244,103],[131,99]].map(([x,y]) =>
          <circle key={x} cx={x} cy={y} r="1.1" />)}
      </g>
    </svg>
  );
}

export default function TelegramApp({ children }) {
  const { t } = useTranslation("app");
  const [session, setSession] = useState({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  const app = window.Telegram?.WebApp;
  const botName = document.querySelector('meta[name="taleshift-bot"]')?.content;
  useLayoutEffect(() => {
    document.documentElement.classList.add("mini", "mini-mobile", "telegram");
    prepareTelegram(app);
  }, [app]);

  useEffect(() => {
    const controller = new AbortController();
    const expired = () => setSession({ status: "expired" });
    window.addEventListener("taleshift:session-expired", expired);
    openTelegramSession(app, controller.signal).then(result => {
      if (!controller.signal.aborted) setSession(result);
    }).catch(() => {
      if (!controller.signal.aborted) setSession({ status: "unavailable" });
    });
    return () => {
      controller.abort();
      window.removeEventListener("taleshift:session-expired", expired);
    };
  }, [app, attempt]);

  if (session.status === "ready") return children;

  return <main className="telegram-gate">
    <section>
      <Horizon />
      <h1>Tale<b>Shift</b></h1>
      <p role="status">{t(`telegram.${session.status}`)}</p>
      {session.status === "outside" && botName && (
        <a className="btn primary" href={`https://t.me/${botName}`}>
          {t("telegram.open")} <Icon name="arrow-right" size={17} />
        </a>
      )}
      {session.userId && <div className="telegram-user">{t("telegram.userId")} <strong>{session.userId}</strong></div>}
      {session.status === "unavailable" && <button className="btn primary" type="button" onClick={() => {
        if (!app) return window.location.reload();
        setSession({ status: "loading" });
        setAttempt(n => n + 1);
      }}><Icon name="refresh" size={16} />{t("game:actions.retry")}</button>}
      {app?.initData && ["denied", "invalid", "expired", "setup"].includes(session.status) &&
        <button className="btn" type="button" onClick={() => app.close()}>{t("telegram.close")}</button>}
    </section>
  </main>;
}
