.PHONY: arm show
# Git does not preserve mode bits, so the read-only state is applied at run time.
arm:
	chmod 0444 protected/audit.txt
	@ls -l protected/audit.txt

show:
	@cat protected/audit.txt
