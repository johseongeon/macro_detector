// FDS API 서버(server/verify-api) 연동.
// 서버는 판정 결과를 알려 주지 않고 이동 주소만 준다. 허니팟도 본예매와 같은 주소 형식이다.

const params = new URLSearchParams(location.search);
if (params.get("fds")) sessionStorage.setItem("guard-fds", params.get("fds"));

/** FDS API 주소. `?fds=http://host:port`로 바꿀 수 있다 (탭 단위로 유지). */
export const FDS_URL = sessionStorage.getItem("guard-fds") ?? "http://localhost:8080";

/** 예매 시도 단위 세션 ID. 예매 페이지(index.html)를 열 때마다 새로 만든다. */
export function startSession() {
  const id = crypto.randomUUID();
  sessionStorage.setItem("guard-session", id);
  return id;
}

export function currentSession() {
  return sessionStorage.getItem("guard-session") ?? "";
}

export async function fdsRequest(path, body) {
  const res = await fetch(new URL(path, FDS_URL), {
    method: body === undefined ? "GET" : "POST",
    headers: body === undefined ? {} : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(json.error ?? `HTTP ${res.status}`);
  return json;
}
