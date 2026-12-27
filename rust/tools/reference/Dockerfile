# Reference programs for the fixtures. See README.md in this folder.
FROM python:3.12-slim
RUN pip install --no-cache-dir pyscf==2.15.1 basis_set_exchange==0.12
RUN pip install --no-cache-dir geometric==1.1.1
WORKDIR /repo/rust/tools/reference
ENTRYPOINT ["python", "make_fixtures.py"]
