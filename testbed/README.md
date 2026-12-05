# Testbed — 모의 예매 사이트 + 데이터 수집 서버

데이터 수집과 매크로 재현에 쓰는 페이지와, 라벨을 붙인 세션을 저장하는 서버입니다(표준 라이브러리만 사용).

```bash
python3 testbed/server.py            # http://127.0.0.1:5173/
python3 -m unittest discover testbed # 서버 테스트
```

보안 브라우저에서 `http://localhost:5173/`을 열면 수집기가 동작하고, 개발용 패널(신뢰도·데이터 저장)이 나타납니다.
저장한 세션은 `ml/datasets/raw/`에 쌓입니다. 이후 과정은 루트 README의 "학습 데이터 수집"을 참고하세요.
